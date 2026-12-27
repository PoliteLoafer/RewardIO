use super::account::UserId;
use super::token::TokenHash;
use time::{Duration, OffsetDateTime};

/// `last_seen_at` is written at most once per interval, so most requests only read the session.
const TOUCH_INTERVAL: Duration = Duration::minutes(1);

/// The longest timeout accepted. Past it a session is as good as endless, and a much larger value
/// would overflow the date of its end.
const MAX_TIMEOUT: Duration = Duration::days(365);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub token_hash: TokenHash,
    pub user_id: UserId,
    pub created_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

impl Session {
    /// Whether `last_seen_at` is old enough to be written again.
    #[must_use]
    pub fn needs_touch(&self, now: OffsetDateTime) -> bool {
        now - self.last_seen_at >= TOUCH_INTERVAL
    }
}

/// How long sessions live: they end after `idle_timeout` without requests, and after
/// `absolute_timeout` in any case (OWASP Session Management Cheat Sheet, "Session Expiration").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionPolicy {
    idle_timeout: Duration,
    absolute_timeout: Duration,
}

impl SessionPolicy {
    /// # Errors
    ///
    /// Returns a message if a timeout is zero or too large, or the idle timeout is longer than
    /// the absolute one.
    pub fn from_secs(idle_secs: u64, absolute_secs: u64) -> Result<Self, String> {
        let to_duration = |secs: u64| {
            i64::try_from(secs)
                .ok()
                .map(Duration::seconds)
                .filter(|timeout| (Duration::seconds(1)..=MAX_TIMEOUT).contains(timeout))
                .ok_or_else(|| {
                    format!(
                        "a session timeout must be between 1 and {} seconds",
                        MAX_TIMEOUT.whole_seconds()
                    )
                })
        };
        let idle_timeout = to_duration(idle_secs)?;
        let absolute_timeout = to_duration(absolute_secs)?;

        if idle_timeout > absolute_timeout {
            return Err(
                "the idle session timeout must not exceed the absolute timeout".to_string(),
            );
        }
        Ok(Self {
            idle_timeout,
            absolute_timeout,
        })
    }

    #[must_use]
    pub fn idle_timeout(&self) -> Duration {
        self.idle_timeout
    }

    #[must_use]
    pub fn absolute_timeout(&self) -> Duration {
        self.absolute_timeout
    }

    #[must_use]
    pub fn start(&self, token_hash: TokenHash, user_id: UserId, now: OffsetDateTime) -> Session {
        Session {
            token_hash,
            user_id,
            created_at: now,
            last_seen_at: now,
            expires_at: now + self.absolute_timeout,
        }
    }

    #[must_use]
    pub fn is_live(&self, session: &Session, now: OffsetDateTime) -> bool {
        now < session.expires_at && now < session.last_seen_at + self.idle_timeout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policy_rejects_bad_timeouts() {
        SessionPolicy::from_secs(0, 60).unwrap_err();
        SessionPolicy::from_secs(120, 60).unwrap_err();
        SessionPolicy::from_secs(u64::MAX, u64::MAX).unwrap_err();
        // Fits an `i64`, but the end of such a session would be past the year 9999.
        SessionPolicy::from_secs(1800, 999_999_999_999).unwrap_err();
        SessionPolicy::from_secs(1800, 365 * 24 * 60 * 60).unwrap();
        SessionPolicy::from_secs(60, 60).unwrap();
    }

    #[test]
    fn session_ends_at_idle_or_absolute_timeout() {
        let policy = SessionPolicy::from_secs(600, 3600).unwrap();
        let start = OffsetDateTime::UNIX_EPOCH;
        let mut session = policy.start(TokenHash([1; 32]), UserId(1), start);

        assert!(policy.is_live(&session, start + Duration::seconds(599)));
        assert!(!policy.is_live(&session, start + Duration::seconds(600)));

        // Active all along, the session still ends at the absolute timeout.
        session.last_seen_at = start + Duration::seconds(3500);
        assert!(policy.is_live(&session, start + Duration::seconds(3599)));
        assert!(!policy.is_live(&session, start + Duration::seconds(3600)));
    }

    #[test]
    fn last_seen_is_written_once_a_minute() {
        let policy = SessionPolicy::from_secs(600, 3600).unwrap();
        let start = OffsetDateTime::UNIX_EPOCH;
        let session = policy.start(TokenHash([1; 32]), UserId(1), start);

        assert!(!session.needs_touch(start + Duration::seconds(59)));
        assert!(session.needs_touch(start + Duration::seconds(60)));
    }
}
