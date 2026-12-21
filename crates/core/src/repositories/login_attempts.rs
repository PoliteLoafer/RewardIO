use crate::domain::login_attempts::{Admission, LockoutPolicy};
use crate::errors::RepositoryError;
use async_trait::async_trait;
use std::fmt;
use time::OffsetDateTime;

#[async_trait]
pub trait LoginAttemptRepository: Send + Sync + fmt::Debug {
    /// Applies [`LockoutPolicy::admit`] to the stored attempts of `login_key` (none stored counts
    /// as zero) and stores the result, as one atomic step: concurrent attempts are each counted.
    async fn admit(
        &self,
        login_key: &str,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, RepositoryError>;

    /// Forgets the attempts of `login_key` after a successful sign-in.
    async fn reset(&self, login_key: &str) -> Result<(), RepositoryError>;

    /// Deletes the attempts of logins with no attempt since `before`, and returns how many.
    async fn delete_stale(&self, before: OffsetDateTime) -> Result<u64, RepositoryError>;
}
