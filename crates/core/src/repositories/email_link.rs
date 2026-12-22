use crate::domain::email_link::{EmailLink, EmailLinkPolicy, LinkPurpose};
use crate::domain::login_attempts::Admission;
use crate::domain::token::TokenHash;
use crate::domain::user::UserId;
use crate::errors::RepositoryError;
use async_trait::async_trait;
use std::fmt;
use time::OffsetDateTime;

#[async_trait]
pub trait EmailLinkRepository: Send + Sync + fmt::Debug {
    /// Applies [`EmailLinkPolicy::admit`] to the earlier links of the same user and purpose,
    /// and stores `link` if it is allowed, as one atomic step: concurrent requests cannot get
    /// past the limit.
    async fn issue(
        &self,
        link: &EmailLink,
        policy: &EmailLinkPolicy,
    ) -> Result<Admission, RepositoryError>;

    /// Looks a link up without using it.
    async fn find(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError>;

    /// Deletes the link and returns it, expired or not. Of two concurrent calls with the same
    /// token, only one gets it: a link works once.
    async fn take(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError>;

    /// Deletes every link of the user with this purpose.
    async fn delete_for_user(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
    ) -> Result<(), RepositoryError>;

    /// Deletes the links created before `before`, and returns how many there were.
    async fn delete_created_before(&self, before: OffsetDateTime) -> Result<u64, RepositoryError>;
}
