use crate::domain::email_link::LinkPurpose;
use crate::domain::token::SecretToken;
use async_trait::async_trait;
use std::fmt;

/// Failures of a [`Mailer`]. The messages may name the mail server, never the token.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MailError {
    /// Too many emails are waiting to go out; this one was dropped.
    #[error("the outgoing mail queue is full")]
    Busy,
    #[error("email could not be sent: {0}")]
    Failed(String),
}

/// Sends the emails with links. The wording, the site's address and the mail server are the
/// implementation's business.
#[async_trait]
pub trait Mailer: Send + Sync + fmt::Debug {
    /// Hands over an email to `to` with a link for `purpose` that carries `token`. Delivery may
    /// happen later; a delivery that fails then is only logged.
    async fn send_link(
        &self,
        to: &str,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<(), MailError>;
}
