use super::PostgresAuthStore;
use crate::error::store_error;
use async_trait::async_trait;
use rewardio_core::StoreError;
use rewardio_core::auth::{Admission, LockoutPolicy, Login, LoginAttemptStore, LoginAttempts};
use sqlx::{FromRow, PgConnection};
use time::OffsetDateTime;

#[derive(FromRow)]
struct AttemptsRow {
    failures: i32,
    locked_until: Option<OffsetDateTime>,
}

#[async_trait]
impl LoginAttemptStore for PostgresAuthStore {
    async fn admit_attempt(
        &self,
        login: &Login,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;

        // One statement that creates the row or locks the existing one. The update changes
        // nothing: without it, a conflict would leave the row unlocked, and a concurrent reset
        // could delete it before it is read.
        let row: AttemptsRow = sqlx::query_as(
            "INSERT INTO login_attempts (login_key, failures, locked_until, updated_at)
             VALUES ($1, 0, NULL, $2)
             ON CONFLICT (login_key) DO UPDATE SET login_key = EXCLUDED.login_key
             RETURNING failures, locked_until",
        )
        .bind(login.as_str())
        .bind(now)
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;

        let current = LoginAttempts::try_from(row)?;
        let (admission, next) = policy.admit(current, now);
        if next != current {
            save(&mut tx, login, next, Some(now)).await?;
        }

        tx.commit().await.map_err(store_error)?;
        Ok(admission)
    }

    async fn withdraw_attempt(&self, login: &Login) -> Result<(), StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;
        let row: Option<AttemptsRow> = sqlx::query_as(
            "SELECT failures, locked_until FROM login_attempts WHERE login_key = $1 FOR UPDATE",
        )
        .bind(login.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(store_error)?;
        if let Some(row) = row {
            let attempts = LoginAttempts::try_from(row)?;
            save(&mut tx, login, attempts.withdraw_one(), None).await?;
        }
        tx.commit().await.map_err(store_error)
    }

    async fn reset_attempts(&self, login: &Login) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM login_attempts WHERE login_key = $1")
            .bind(login.as_str())
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(())
    }

    async fn delete_stale_attempts(&self, before: OffsetDateTime) -> Result<u64, StoreError> {
        let deleted = sqlx::query("DELETE FROM login_attempts WHERE updated_at < $1")
            .bind(before)
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(deleted.rows_affected())
    }
}

impl TryFrom<AttemptsRow> for LoginAttempts {
    type Error = StoreError;

    fn try_from(row: AttemptsRow) -> Result<Self, StoreError> {
        Ok(Self {
            failures: u32::try_from(row.failures).map_err(|_negative| {
                StoreError::Corrupt("login_attempts.failures is negative".to_string())
            })?,
            locked_until: row.locked_until,
        })
    }
}

/// Stores the attempts, with the time of the last one if it is new.
async fn save(
    tx: &mut PgConnection,
    login: &Login,
    attempts: LoginAttempts,
    attempted_at: Option<OffsetDateTime>,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE login_attempts
         SET failures = $2, locked_until = $3, updated_at = COALESCE($4, updated_at)
         WHERE login_key = $1",
    )
    .bind(login.as_str())
    .bind(i32::try_from(attempts.failures).unwrap_or(i32::MAX))
    .bind(attempts.locked_until)
    .bind(attempted_at)
    .execute(tx)
    .await
    .map_err(store_error)?;
    Ok(())
}
