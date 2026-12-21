use crate::errors::map_sqlx_error;
use async_trait::async_trait;
use rewardio_core::{RepositoryError, Session, SessionRepository, SessionTokenHash, UserId};
use sqlx::PgPool;
use std::sync::Arc;
use time::OffsetDateTime;

#[derive(Debug)]
pub struct PostgresSessionRepository {
    pool: Arc<PgPool>,
}

impl PostgresSessionRepository {
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl SessionRepository for PostgresSessionRepository {
    async fn create(&self, session: &Session) -> Result<(), RepositoryError> {
        sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, created_at, last_seen_at, expires_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(session.token_hash.0.as_slice())
        .bind(session.user_id.0)
        .bind(session.created_at)
        .bind(session.last_seen_at)
        .bind(session.expires_at)
        .execute(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn find(
        &self,
        token_hash: &SessionTokenHash,
    ) -> Result<Option<Session>, RepositoryError> {
        let row: Option<(i32, OffsetDateTime, OffsetDateTime, OffsetDateTime)> = sqlx::query_as(
            "SELECT user_id, created_at, last_seen_at, expires_at
             FROM sessions WHERE token_hash = $1",
        )
        .bind(token_hash.0.as_slice())
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        Ok(
            row.map(|(user_id, created_at, last_seen_at, expires_at)| Session {
                token_hash: *token_hash,
                user_id: UserId(user_id),
                created_at,
                last_seen_at,
                expires_at,
            }),
        )
    }

    async fn touch(
        &self,
        token_hash: &SessionTokenHash,
        at: OffsetDateTime,
    ) -> Result<(), RepositoryError> {
        sqlx::query("UPDATE sessions SET last_seen_at = $2 WHERE token_hash = $1")
            .bind(token_hash.0.as_slice())
            .bind(at)
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn delete(&self, token_hash: &SessionTokenHash) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(token_hash.0.as_slice())
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn delete_for_user(&self, user_id: UserId) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1")
            .bind(user_id.0)
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn delete_expired(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, RepositoryError> {
        let result =
            sqlx::query("DELETE FROM sessions WHERE expires_at <= $1 OR last_seen_at <= $2")
                .bind(now)
                .bind(idle_since)
                .execute(self.pool.as_ref())
                .await
                .map_err(map_sqlx_error)?;
        Ok(result.rows_affected())
    }
}
