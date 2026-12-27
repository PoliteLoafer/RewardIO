use crate::errors::{InfraError, map_sqlx_error};
use async_trait::async_trait;
use rewardio_core::{
    Admission, LockoutPolicy, LoginAttemptRepository, LoginAttempts, RepositoryError,
};
use sqlx::PgPool;
use std::sync::Arc;
use time::OffsetDateTime;

#[derive(Debug)]
pub struct PostgresLoginAttemptRepository {
    pool: Arc<PgPool>,
}

impl PostgresLoginAttemptRepository {
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl LoginAttemptRepository for PostgresLoginAttemptRepository {
    async fn admit(
        &self,
        login_key: &str,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, RepositoryError> {
        // One transaction with the row locked (FOR UPDATE): concurrent attempts for the same
        // login wait for each other, so each one is counted.
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;

        sqlx::query(
            "INSERT INTO login_attempts (login_key, failures, locked_until, updated_at)
             VALUES ($1, 0, NULL, $2)
             ON CONFLICT (login_key) DO NOTHING",
        )
        .bind(login_key)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

        let (failures, locked_until): (i32, Option<OffsetDateTime>) = sqlx::query_as(
            "SELECT failures, locked_until FROM login_attempts WHERE login_key = $1 FOR UPDATE",
        )
        .bind(login_key)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

        let current = LoginAttempts {
            failures: u32::try_from(failures).map_err(|_negative| {
                InfraError::DataMapping(format!("negative login failure count: {failures}"))
            })?,
            locked_until,
        };
        let (admission, next) = policy.admit(current, now);

        if next != current {
            sqlx::query(
                "UPDATE login_attempts SET failures = $2, locked_until = $3, updated_at = $4
                 WHERE login_key = $1",
            )
            .bind(login_key)
            .bind(i32::try_from(next.failures).unwrap_or(i32::MAX))
            .bind(next.locked_until)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;
        }

        tx.commit().await.map_err(map_sqlx_error)?;
        Ok(admission)
    }

    async fn reset(&self, login_key: &str) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM login_attempts WHERE login_key = $1")
            .bind(login_key)
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn delete_stale(&self, before: OffsetDateTime) -> Result<u64, RepositoryError> {
        let result = sqlx::query("DELETE FROM login_attempts WHERE updated_at < $1")
            .bind(before)
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(result.rows_affected())
    }
}
