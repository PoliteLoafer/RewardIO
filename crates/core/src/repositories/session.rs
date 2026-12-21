use crate::domain::session::{Session, SessionTokenHash};
use crate::domain::user::UserId;
use crate::errors::RepositoryError;
use async_trait::async_trait;
use std::fmt;
use time::OffsetDateTime;

#[async_trait]
pub trait SessionRepository: Send + Sync + fmt::Debug {
    async fn create(&self, session: &Session) -> Result<(), RepositoryError>;

    async fn find(&self, token_hash: &SessionTokenHash)
    -> Result<Option<Session>, RepositoryError>;

    /// Sets `last_seen_at`.
    async fn touch(
        &self,
        token_hash: &SessionTokenHash,
        at: OffsetDateTime,
    ) -> Result<(), RepositoryError>;

    async fn delete(&self, token_hash: &SessionTokenHash) -> Result<(), RepositoryError>;

    async fn delete_for_user(&self, user_id: UserId) -> Result<(), RepositoryError>;

    /// Deletes the sessions that expired by `now` or have not been used since `idle_since`, and
    /// returns how many there were.
    async fn delete_expired(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, RepositoryError>;
}
