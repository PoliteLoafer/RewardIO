use crate::domain::user::UserId;
use base64ct::{Base64UrlUnpadded, Encoding};
use sha2::{Digest, Sha256};
use std::fmt;
use time::{Duration, OffsetDateTime};
use zeroize::Zeroizing;

/// Random bytes in a session token: 256 bits, far above OWASP's 64-bit minimum for session IDs.
const TOKEN_BYTES: usize = 32;

/// `last_seen_at` is written at most once per interval, so most requests only read the session.
const TOUCH_INTERVAL: Duration = Duration::minutes(1);

/// The secret a browser holds in its session cookie.
///
/// The server stores only its [`SessionTokenHash`], so a leaked sessions table cannot be used to
/// sign in. The bytes are wiped when the token is dropped, and `Debug` never shows them.
pub struct SessionToken(Zeroizing<[u8; TOKEN_BYTES]>);

impl SessionToken {
    /// Draws a new token from the operating system's random number generator.
    ///
    /// # Errors
    ///
    /// Returns an error if the operating system's random number generator fails.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut bytes = Zeroizing::new([0_u8; TOKEN_BYTES]);
        getrandom::fill(bytes.as_mut_slice())?;
        Ok(Self(bytes))
    }

    /// Reads a token in its cookie form. Anything but 32 bytes of unpadded base64url is `None`.
    #[must_use]
    pub fn parse(encoded: &str) -> Option<Self> {
        let mut bytes = Zeroizing::new([0_u8; TOKEN_BYTES]);
        let decoded_len = Base64UrlUnpadded::decode(encoded, bytes.as_mut_slice())
            .ok()?
            .len();
        (decoded_len == TOKEN_BYTES).then_some(Self(bytes))
    }

    /// The cookie form: 43 characters of unpadded base64url.
    #[must_use]
    pub fn encode(&self) -> String {
        Base64UrlUnpadded::encode_string(self.0.as_slice())
    }

    #[must_use]
    pub fn hash(&self) -> SessionTokenHash {
        SessionTokenHash(Sha256::digest(self.0.as_slice()).into())
    }
}

// Written by hand: the token is a bearer secret (M-PUBLIC-DEBUG).
impl fmt::Debug for SessionToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SessionToken(<redacted>)")
    }
}

/// SHA-256 of a session token: the key under which the session is stored. A plain hash is enough
/// because the token is random, not chosen by a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionTokenHash(pub [u8; 32]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub token_hash: SessionTokenHash,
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
                .filter(|secs| *secs > 0)
                .map(Duration::seconds)
                .ok_or_else(|| {
                    format!("session timeout must be between 1 and {} seconds", i64::MAX)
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
    pub fn start(
        &self,
        token_hash: SessionTokenHash,
        user_id: UserId,
        now: OffsetDateTime,
    ) -> Session {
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
    fn token_round_trips_through_its_cookie_form() {
        let token = SessionToken::generate().unwrap();
        let encoded = token.encode();

        assert_eq!(encoded.len(), 43);
        let parsed = SessionToken::parse(&encoded).unwrap();
        assert_eq!(parsed.hash(), token.hash());
    }

    #[test]
    fn two_tokens_differ() {
        let first = SessionToken::generate().unwrap();
        let second = SessionToken::generate().unwrap();

        assert_ne!(first.hash(), second.hash());
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        let too_short = Base64UrlUnpadded::encode_string(&[7_u8; 31]);
        let too_long = Base64UrlUnpadded::encode_string(&[7_u8; 33]);

        for input in ["", "not base64!", too_short.as_str(), too_long.as_str()] {
            assert!(SessionToken::parse(input).is_none(), "{input}");
        }
    }

    #[test]
    fn hash_is_sha256_of_the_token_bytes() {
        let token = SessionToken::parse(&Base64UrlUnpadded::encode_string(&[0_u8; 32])).unwrap();

        // SHA-256 of 32 zero bytes.
        assert_eq!(
            token.hash().0[..4],
            [0x66, 0x68, 0x7a, 0xad],
            "{:?}",
            token.hash()
        );
    }

    #[test]
    fn debug_hides_the_token() {
        let token = SessionToken::generate().unwrap();

        let debug = format!("{token:?}");

        assert!(!debug.contains(&token.encode()), "leaked: {debug}");
    }

    #[test]
    fn policy_rejects_bad_timeouts() {
        SessionPolicy::from_secs(0, 60).unwrap_err();
        SessionPolicy::from_secs(120, 60).unwrap_err();
        SessionPolicy::from_secs(u64::MAX, u64::MAX).unwrap_err();
        SessionPolicy::from_secs(60, 60).unwrap();
    }

    #[test]
    fn session_ends_at_idle_or_absolute_timeout() {
        let policy = SessionPolicy::from_secs(600, 3600).unwrap();
        let start = OffsetDateTime::UNIX_EPOCH;
        let mut session = policy.start(SessionTokenHash([1; 32]), UserId(1), start);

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
        let session = policy.start(SessionTokenHash([1; 32]), UserId(1), start);

        assert!(!session.needs_touch(start + Duration::seconds(59)));
        assert!(session.needs_touch(start + Duration::seconds(60)));
    }
}
