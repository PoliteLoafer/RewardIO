use super::{AUDIT, AuthService, new_token, too_many_attempts};
use crate::auth::account::User;
use crate::auth::email::{Delivery, LinkPurpose, MailError};
use crate::auth::error::AuthError;
use crate::auth::lockout::Admission;
use crate::auth::token::SecretToken;

impl AuthService {
    /// Queues another email with a link to verify the user's address.
    ///
    /// # Errors
    ///
    /// [`AuthError::EmailAlreadyVerified`], or [`AuthError::TooManyAttempts`] over the email limit.
    pub async fn send_verification_email(&self, user: &User) -> Result<(), AuthError> {
        if user.email_verified {
            return Err(AuthError::EmailAlreadyVerified);
        }
        let now = self.clock.now();
        let admission = self
            .store
            .queue_email(
                user.id,
                LinkPurpose::VerifyEmail,
                now,
                &self.policies.email_limits,
            )
            .await?;
        match admission {
            Admission::Allowed => Ok(()),
            Admission::Locked { until } => Err(too_many_attempts(now, until)),
        }
    }

    /// Marks the address of the link's user as verified. The link works once.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidLink`] for a link that does not work (any more).
    pub async fn verify_email(&self, token: &str) -> Result<(), AuthError> {
        let link = SecretToken::parse(token)
            .ok_or(AuthError::InvalidLink)?
            .hash();
        let user_id = self
            .store
            .verify_email(&link, self.clock.now())
            .await?
            .ok_or(AuthError::InvalidLink)?;
        tracing::info!(target: AUDIT, user_id = user_id.0, "email verified");
        Ok(())
    }

    /// Sends the next queued email that is due. Returns whether there was one, so a caller can go
    /// on until the queue is empty. A failed delivery is not an error: it is tried again later.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage or the random generator fails.
    pub async fn deliver_next_email(&self) -> Result<bool, AuthError> {
        let policy = &self.policies.delivery;
        let token = new_token()?;
        let Some(email) = self
            .store
            .claim_email(&token.hash(), self.clock.now(), policy)
            .await?
        else {
            return Ok(false);
        };
        let (user_id, purpose) = (email.user_id.0, email.purpose);

        match self.mailer.send_link(&email.to, purpose, &token).await {
            Ok(()) => {
                self.store.finish_email(email.id, Delivery::Sent).await?;
                tracing::info!(target: AUDIT, user_id, ?purpose, "email sent");
            }
            Err(MailError::Unavailable(error)) if email.attempt < policy.max_attempts => {
                // The claim has already scheduled the next attempt.
                let attempt = email.attempt;
                tracing::warn!(
                    user_id,
                    ?purpose,
                    attempt,
                    error,
                    "email not sent, will try again"
                );
            }
            Err(error) => {
                self.store.finish_email(email.id, Delivery::Failed).await?;
                tracing::warn!(user_id, ?purpose, error = %error, "email not sent, given up");
            }
        }
        Ok(true)
    }
}
