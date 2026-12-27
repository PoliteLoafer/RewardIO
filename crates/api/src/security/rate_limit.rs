use super::client_ip::ClientIp;
use crate::http::ApiError;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::Response;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Requests per minute and client address to the endpoints that check a password or deal with
/// emailed links.
///
/// A person signs in a few times a day; a script guessing passwords across many accounts
/// (credential stuffing) is slowed down here, before the per-login lockout.
pub const AUTH_REQUESTS_PER_MINUTE: u32 = 20;

/// Counts requests per client address in fixed windows, the same for every client.
///
/// The counts live in memory: each backend instance counts on its own, and a restart starts from
/// zero.
#[derive(Debug)]
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    current: Mutex<Option<Window>>,
}

#[derive(Debug)]
struct Window {
    started: Instant,
    counts: HashMap<IpAddr, u32>,
}

impl RateLimiter {
    #[must_use]
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            current: Mutex::new(None),
        }
    }

    /// Counts a request from `client`. Over the limit, returns how long until it may retry.
    ///
    /// # Errors
    ///
    /// Returns the time until the window ends when the limit is reached.
    pub fn check(&self, client: IpAddr, now: Instant) -> Result<(), Duration> {
        // The counts stay consistent even if a thread panicked while holding the lock.
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);

        let elapsed = |window: &Window| now.duration_since(window.started);
        // A new window drops all the counts at once, so the map never holds more addresses than
        // sent requests within one window, and no request pays for a clean-up.
        let window = match current.take() {
            Some(window) if elapsed(&window) < self.window => window,
            _ => Window {
                started: now,
                counts: HashMap::new(),
            },
        };
        let remaining = self.window.saturating_sub(elapsed(&window));
        let count = current
            .insert(window)
            .counts
            .entry(bucket(client))
            .or_insert(0);

        if *count >= self.limit {
            return Err(remaining);
        }
        *count += 1;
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

/// A budget of requests per client. Routes that share a value share the budget.
#[derive(Clone, Debug)]
pub struct RateLimit {
    limiter: Arc<RateLimiter>,
    client_ip: ClientIp,
}

impl RateLimit {
    #[must_use]
    pub fn per_minute(limit: u32, client_ip: ClientIp) -> Self {
        Self {
            limiter: Arc::new(RateLimiter::new(limit, Duration::from_mins(1))),
            client_ip,
        }
    }
}

/// Middleware that lets a client through up to its limit.
///
/// # Errors
///
/// Answers 429 with `Retry-After` over the limit.
pub async fn limit_requests(
    State(limit): State<RateLimit>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip());
    let client = limit.client_ip.resolve(peer, request.headers());

    match limit.limiter.check(client, Instant::now()) {
        Ok(()) => Ok(next.run(request).await),
        Err(retry_after) => {
            tracing::warn!(client = %client, "request rate limit reached");
            let error = ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many requests, try again later",
            );
            // Rounded up, so a client that waits as told is let through.
            Err(error.with_retry_after(retry_after.as_secs() + 1))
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
