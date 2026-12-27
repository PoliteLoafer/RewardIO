use super::PostgresAuthStore;
use super::rows::{UserRow, user_columns};
use crate::error::store_error;
use async_trait::async_trait;
use rewardio_core::StoreError;
use rewardio_core::auth::{PasswordVersion, Session, SessionStore, TokenHash, User, UserId};
use sqlx::{FromRow, PgExecutor};
use time::OffsetDateTime;

#[derive(FromRow)]
struct SessionRow {
    created_at: OffsetDateTime,
    last_seen_at: OffsetDateTime,
    expires_at: OffsetDateTime,
    #[sqlx(flatten)]
    user: UserRow,
}

#[async_trait]
impl SessionStore for PostgresAuthStore {
    async fn open_session(
        &self,
        session: &Session,
        version: PasswordVersion,
    ) -> Result<bool, StoreError> {
        // FOR SHARE waits for a password change under way, and checks the version after it.
        let inserted = sqlx::query(
            "INSERT INTO sessions (token_hash, user_id, created_at, last_seen_at, expires_at)
             SELECT $1, id, $4, $5, $6 FROM users
             WHERE id = $2 AND password_version = $3 AND status = 'active'
             FOR SHARE",
        )
        .bind(session.token_hash.0.as_slice())
        .bind(session.user_id.0)
        .bind(version.0)
        .bind(session.created_at)
        .bind(session.last_seen_at)
        .bind(session.expires_at)
        .execute(&self.pool)
        .await
        .map_err(store_error)?;
        Ok(inserted.rows_affected() == 1)
    }

    async fn find_session(
        &self,
        token_hash: &TokenHash,
    ) -> Result<Option<(Session, User)>, StoreError> {
        let row: Option<SessionRow> = sqlx::query_as(concat!(
            "SELECT s.created_at, s.last_seen_at, s.expires_at, ",
            user_columns!(),
            " FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1"
        ))
        .bind(token_hash.0.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(store_error)?;

        row.map(|row| {
            let user = User::try_from(row.user)?;
            let session = Session {
                token_hash: *token_hash,
                user_id: user.id,
                created_at: row.created_at,
                last_seen_at: row.last_seen_at,
                expires_at: row.expires_at,
            };
            Ok((session, user))
        })
        .transpose()
    }

    async fn touch_session(
        &self,
        token_hash: &TokenHash,
        at: OffsetDateTime,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE sessions SET last_seen_at = $2 WHERE token_hash = $1")
            .bind(token_hash.0.as_slice())
            .bind(at)
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(())
    }

    async fn end_session(&self, token_hash: &TokenHash) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
            .bind(token_hash.0.as_slice())
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(())
    }

    async fn end_sessions_of(&self, user_id: UserId) -> Result<(), StoreError> {
        delete_all(&self.pool, user_id).await
    }

    async fn delete_expired_sessions(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let deleted =
            sqlx::query("DELETE FROM sessions WHERE expires_at <= $1 OR last_seen_at <= $2")
                .bind(now)
                .bind(idle_since)
                .execute(&self.pool)
                .await
                .map_err(store_error)?;
        Ok(deleted.rows_affected())
    }
}

/// Stores a session for a user whose row the transaction has locked.
pub(super) async fn insert(
    executor: impl PgExecutor<'_>,
    session: &Session,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, created_at, last_seen_at, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(session.token_hash.0.as_slice())
    .bind(session.user_id.0)
    .bind(session.created_at)
    .bind(session.last_seen_at)
    .bind(session.expires_at)
    .execute(executor)
    .await
    .map_err(store_error)?;
    Ok(())
}

pub(super) async fn delete_all(
    executor: impl PgExecutor<'_>,
    user_id: UserId,
) -> Result<(), StoreError> {
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(user_id.0)
        .execute(executor)
        .await
        .map_err(store_error)?;
    Ok(())
}
