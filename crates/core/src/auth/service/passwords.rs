use super::{AUDIT, AuthService, new_token};
use crate::auth::account::{Email, User, UserStatus};
use crate::auth::email::LinkPurpose;
use crate::auth::error::AuthError;
use crate::auth::lockout::Admission;
use crate::auth::password::{NewPassword, Password, PasswordVersion, Verification};
use crate::auth::store::PasswordChange;
use crate::auth::token::SecretToken;

impl AuthService {
    /// Changes the password, ends every session of the user and starts a new one, whose token it
    /// returns.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidInput`] if the new password breaks a rule,
    /// [`AuthError::WrongCurrentPassword`], [`AuthError::TooManyAttempts`] while the login is
    /// locked, [`AuthError::Busy`] when hashing is at capacity.
    pub async fn change_password(
        &self,
        user: &User,
        current: &Password,
        new: Password,
    ) -> Result<SecretToken, AuthError> {
        let new = NewPassword::check(new, &user.login, &user.email)?;

        // A stolen session must not become a way to guess the password without limits.
        self.admit_attempt(&user.login).await?;
        let outcome = self.check_current_password(user, current).await;
        let Some(current_version) = self.settle_attempt(&user.login, outcome).await? else {
            return Err(AuthError::WrongCurrentPassword);
        };
        self.store.reset_attempts(&user.login).await?;

        let new_hash = self.hasher.hash(new.as_password()).await?;
        let token = new_token()?;
        let session = self
            .policies
            .sessions
            .start(token.hash(), user.id, self.clock.now());
        let changed = self
            .store
            .change_password(PasswordChange {
                current_version,
                new_hash: &new_hash,
                session: &session,
            })
            .await?;
        if !changed {
            // Another change won the race; this one's "current password" is no longer current.
            return Err(AuthError::WrongCurrentPassword);
        }

        tracing::info!(target: AUDIT, user_id = user.id.0, "password changed");
        Ok(token)
    }

    /// Queues a password reset email if an active account has this address. Whether one does, or
    /// the email limit is reached, is only logged.
    ///
    /// The work differs between a known and an unknown address, and so does its duration: do not
    /// make the client wait for it.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage fails.
    pub async fn request_password_reset(&self, email: &Email) -> Result<(), AuthError> {
        let Some(user) = self.store.find_user_by_email(email).await? else {
            tracing::info!(target: AUDIT, "password reset requested for an unknown email");
            return Ok(());
        };
        let user_id = user.id.0;
        if user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "password reset refused: account blocked");
            return Ok(());
        }

        let admission = self
            .store
            .queue_email(
                user.id,
                LinkPurpose::ResetPassword,
                self.clock.now(),
                &self.policies.email_limits,
            )
            .await?;
        match admission {
            Admission::Allowed => {
                tracing::info!(target: AUDIT, user_id, "password reset requested");
            }
            Admission::Locked { .. } => {
                tracing::info!(target: AUDIT, user_id, "password reset email refused: sent too often");
            }
        }
        Ok(())
    }

    /// Sets a new password with a reset link and ends every session of the user. It does not sign
    /// the user in. The link works once.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidLink`], [`AuthError::AccountBlocked`], [`AuthError::InvalidInput`] if
    /// the new password breaks a rule, [`AuthError::Busy`] when hashing is at capacity. The link
    /// still works after the last two.
    pub async fn reset_password(&self, token: &str, new: Password) -> Result<(), AuthError> {
        let link = SecretToken::parse(token)
            .ok_or(AuthError::InvalidLink)?
            .hash();
        let now = self.clock.now();

        // The link is checked before the costly hash and used up only after it, so a request that
        // fails on the way leaves it working, and a bad token costs no hash.
        let user = self
            .store
            .find_link_user(&link, LinkPurpose::ResetPassword, now)
            .await?
            .ok_or(AuthError::InvalidLink)?;
        let user_id = user.id.0;
        if user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "password reset refused: account blocked");
            return Err(AuthError::AccountBlocked);
        }
        let new = NewPassword::check(new, &user.login, &user.email)?;
        let new_hash = self.hasher.hash(new.as_password()).await?;

        if !self.store.reset_password(&link, &new_hash, now).await? {
            // A concurrent request with the same link got there first.
            return Err(AuthError::InvalidLink);
        }
        tracing::info!(target: AUDIT, user_id, "password reset");
        Ok(())
    }

    /// The version of the user's password if `current` is that password. An error means that it
    /// was not checked.
    async fn check_current_password(
        &self,
        user: &User,
        current: &Password,
    ) -> Result<Option<PasswordVersion>, AuthError> {
        let Some(account) = self.store.find_account(user.id).await? else {
            return Ok(None);
        };
        match self.hasher.verify(current, &account.password_hash).await? {
            Verification::Valid { .. } => Ok(Some(account.password_version)),
            Verification::Invalid => {
                tracing::info!(target: AUDIT, user_id = user.id.0, "password change refused: wrong password");
                Ok(None)
            }
        }
    }
}
