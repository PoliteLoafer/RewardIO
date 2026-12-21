use crate::error::{error_response, with_retry_after};
use crate::state::AppState;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Requests per minute and client address to the endpoints that check a password.
///
/// A person signs in a few times a day; a script guessing passwords across many accounts
/// (credential stuffing) is slowed down here, before the per-login lockout.
pub const PASSWORD_REQUESTS_PER_MINUTE: u32 = 20;

/// Past this many tracked addresses, addresses whose window has ended are dropped.
const MAX_TRACKED: usize = 100_000;

/// Counts requests per client address in fixed windows. It lives in memory: each backend
/// instance counts on its own, and a restart starts from zero.
#[derive(Debug)]
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    windows: Mutex<HashMap<IpAddr, Window>>,
}

#[derive(Clone, Copy, Debug)]
struct Window {
    started: Instant,
    count: u32,
}

impl RateLimiter {
    #[must_use]
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// Counts a request from `client`. Over the limit, returns how long until it may retry.
    ///
    /// # Errors
    ///
    /// Returns the time until the client's window ends when the limit is reached.
    pub fn check(&self, client: IpAddr, now: Instant) -> Result<(), Duration> {
        // The map stays consistent even if a thread panicked while holding the lock.
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_TRACKED {
            windows.retain(|_, window| now.duration_since(window.started) < self.window);
        }

        let window = windows.entry(bucket(client)).or_insert(Window {
            started: now,
            count: 0,
        });
        let elapsed = now.duration_since(window.started);
        if elapsed >= self.window {
            *window = Window {
                started: now,
                count: 0,
            };
        }
        if window.count >= self.limit {
            return Err(self.window.saturating_sub(elapsed));
        }
        window.count += 1;
        Ok(())
    }
}

/// IPv6 users usually get a whole /64, so it counts as one client; otherwise each address
/// would get its own budget.
fn bucket(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V4(_) => address,
        IpAddr::V6(v6) => {
            let mut segments = v6.segments();
            segments[4..].fill(0);
            IpAddr::V6(Ipv6Addr::from(segments))
        }
    }
}

/// Middleware for the password routes: answers 429 with `Retry-After` over the limit.
pub async fn limit_password_requests(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip());
    let client = state.client_ip.resolve(peer, request.headers());

    match state.password_rate_limit.check(client, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(retry_after) => {
            tracing::warn!(client = %client, "password request rate limit reached");
            let response = error_response(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many requests, try again later",
            );
            // Rounded up, so a client that waits as told is let through.
            with_retry_after(response, retry_after.as_secs() + 1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(203, 0, 113, 7));

    #[test]
    fn requests_over_the_limit_wait_for_the_next_window() {
        let limiter = RateLimiter::new(2, Duration::from_secs(60));
        let start = Instant::now();

        assert_eq!(limiter.check(CLIENT, start), Ok(()));
        assert_eq!(limiter.check(CLIENT, start), Ok(()));
        assert_eq!(
            limiter.check(CLIENT, start + Duration::from_secs(20)),
            Err(Duration::from_secs(40))
        );
        assert_eq!(
            limiter.check(CLIENT, start + Duration::from_secs(60)),
            Ok(())
        );
    }

    #[test]
    fn clients_are_counted_apart() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let now = Instant::now();
        let other = IpAddr::V4(std::net::Ipv4Addr::new(198, 51, 100, 1));

        assert_eq!(limiter.check(CLIENT, now), Ok(()));
        assert_eq!(limiter.check(other, now), Ok(()));
        assert!(limiter.check(CLIENT, now).is_err());
    }

    #[test]
    fn an_ipv6_slash_64_is_one_client() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let now = Instant::now();

        assert_eq!(limiter.check("2001:db8::1".parse().unwrap(), now), Ok(()));
        assert!(
            limiter
                .check("2001:db8::ffff".parse().unwrap(), now)
                .is_err()
        );
        assert_eq!(
            limiter.check("2001:db8:0:1::1".parse().unwrap(), now),
            Ok(())
        );
    }
}
