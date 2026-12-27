//! The use cases of authentication, one file per area.

mod emails;
mod passwords;
mod sessions;
mod sign_up;

pub use sessions::SignedIn;

use super::account::Login;
use super::email::{DeliveryPolicy, EMAIL_RETENTION, EmailLimits, Mailer};
use super::error::AuthError;
use super::lockout::{Admission, LockoutPolicy};
use super::password::PasswordHasher;
use super::session::SessionPolicy;
use super::store::AuthStore;
use super::token::SecretToken;
use crate::clock::Clock;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};

/// Failed attempts of a login are forgotten after a day without new ones.
const FORGET_ATTEMPTS_AFTER: Duration = Duration::days(1);

/// Audit events go to their own tracing target, so they can be routed and kept apart.
const AUDIT: &str = "audit";

/// What the service reaches the outside world through.
#[derive(Clone, Debug)]
pub struct AuthAdapters {
    pub store: Arc<dyn AuthStore>,
    pub hasher: Arc<dyn PasswordHasher>,
    pub mailer: Arc<dyn Mailer>,
    pub clock: Arc<dyn Clock>,
}

/// The limits and timings the service applies.
#[derive(Clone, Copy, Debug)]
pub struct AuthPolicies {
    pub sessions: SessionPolicy,
    pub lockout: LockoutPolicy,
    pub email_limits: EmailLimits,
    pub delivery: DeliveryPolicy,
}

impl AuthPolicies {
    /// The given session timeouts, and the defaults for the rest.
    #[must_use]
    pub fn new(sessions: SessionPolicy) -> Self {
        Self {
            sessions,
            lockout: LockoutPolicy::DEFAULT,
            email_limits: EmailLimits::DEFAULT,
            delivery: DeliveryPolicy::DEFAULT,
        }
    }
}

/// Signs people up and in, keeps their sessions, and changes and resets their passwords.
#[derive(Debug)]
pub struct AuthService {
    store: Arc<dyn AuthStore>,
    hasher: Arc<dyn PasswordHasher>,
    mailer: Arc<dyn Mailer>,
    clock: Arc<dyn Clock>,
    policies: AuthPolicies,
}

impl AuthService {
    #[must_use]
    pub fn new(adapters: AuthAdapters, policies: AuthPolicies) -> Self {
        let AuthAdapters {
            store,
            hasher,
            mailer,
            clock,
        } = adapters;
        Self {
            store,
            hasher,
            mailer,
            clock,
            policies,
        }
    }

    /// Deletes expired sessions and links, old emails, and forgotten sign-in attempts.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage fails.
    pub async fn purge_expired(&self) -> Result<(), AuthError> {
        let now = self.clock.now();
        let sessions = self
            .store
            .delete_expired_sessions(now, now - self.policies.sessions.idle_timeout())
            .await?;
        let login_attempts = self
            .store
            .delete_stale_attempts(now - FORGET_ATTEMPTS_AFTER)
            .await?;
        let emails = self
            .store
            .delete_old_emails(now - EMAIL_RETENTION, now)
            .await?;
        tracing::info!(
            sessions,
            login_attempts,
            emails,
            "purged expired auth records"
        );
        Ok(())
    }

    /// Counts an attempt to check the password of `login`, unless the login is locked.
    async fn admit_attempt(&self, login: &Login) -> Result<(), AuthError> {
        let now = self.clock.now();
        let admission = self
            .store
            .admit_attempt(login, now, &self.policies.lockout)
            .await?;
        if let Admission::Locked { until } = admission {
            tracing::info!(target: AUDIT, "sign-in attempt refused: login locked");
            return Err(too_many_attempts(now, until));
        }
        Ok(())
    }

    /// Passes on the outcome of an admitted attempt. If the password could not be checked, the
    /// attempt is taken back: a busy server must not lock out people who know their password.
    async fn settle_attempt<T>(
        &self,
        login: &Login,
        outcome: Result<T, AuthError>,
    ) -> Result<T, AuthError> {
        if outcome.is_err()
            && let Err(error) = self.store.withdraw_attempt(login).await
        {
            tracing::warn!(error = %error, "could not take back a sign-in attempt");
        }
        outcome
    }
}

fn new_token() -> Result<SecretToken, AuthError> {
    SecretToken::generate()
        .map_err(|error| AuthError::Internal(format!("no random token: {error}")))
}

/// The error for something that is locked until `until`. The wait is rounded up and at least a
/// second, so a client that waits that long finds the lock gone.
fn too_many_attempts(now: OffsetDateTime, until: OffsetDateTime) -> AuthError {
    let remaining = until - now;
    let secs = remaining.whole_seconds() + i64::from(remaining.subsec_nanoseconds() > 0);
    AuthError::TooManyAttempts {
        retry_after_secs: u64::try_from(secs).map_or(1, |secs| secs.max(1)),
    }
}
