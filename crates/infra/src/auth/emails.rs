use super::PostgresAuthStore;
use super::rows::{purpose_from_db, purpose_to_db};
use crate::error::store_error;
use async_trait::async_trait;
use rewardio_core::StoreError;
use rewardio_core::auth::{
    Admission, Delivery, DeliveryPolicy, DueEmail, Email, EmailId, EmailLimits, EmailStore,
    LinkPurpose, TokenHash, UserId,
};
use sqlx::{FromRow, PgConnection, PgExecutor};
use time::OffsetDateTime;

#[derive(FromRow)]
struct DueRow {
    id: i64,
    user_id: i32,
    purpose: String,
    attempts: i32,
    email: String,
}

#[async_trait]
impl EmailStore for PostgresAuthStore {
    async fn queue_email(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
        now: OffsetDateTime,
        limits: &EmailLimits,
    ) -> Result<Admission, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;

        // With the user's row locked, concurrent requests for the same user wait for each other,
        // so each one sees the emails of the ones before. `NO KEY UPDATE` leaves inserts that
        // reference the user (a link, for one) free to go on.
        sqlx::query("SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE")
            .bind(user_id.0)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;
        let requested: Vec<OffsetDateTime> = sqlx::query_scalar(
            "SELECT requested_at FROM email_outbox
             WHERE user_id = $1 AND purpose = $2 AND status <> 'failed' AND requested_at > $3",
        )
        .bind(user_id.0)
        .bind(purpose_to_db(purpose))
        .bind(now - purpose.lifetime())
        .fetch_all(&mut *tx)
        .await
        .map_err(store_error)?;

        let admission = limits.admit(purpose, &requested, now);
        if admission == Admission::Allowed {
            queue(&mut tx, user_id, purpose, now).await?;
        }
        tx.commit().await.map_err(store_error)?;
        Ok(admission)
    }

    async fn claim_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
        policy: &DeliveryPolicy,
    ) -> Result<Option<DueEmail>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;

        let (row, to) = loop {
            let Some(row) = next_due(&mut tx, now, policy).await? else {
                // Keeps the emails given up below.
                tx.commit().await.map_err(store_error)?;
                return Ok(None);
            };
            if let Ok(to) = Email::parse(&row.email) {
                break (row, to);
            }
            // Sign-up accepts no such address, so someone wrote it into the table by hand. An error
            // here would come back at every call and hold up everyone else's emails.
            tracing::error!(
                user_id = row.user_id,
                "email not sent, given up: users.email is not a valid address"
            );
            finish(&mut *tx, row.id, "failed").await?;
        };

        let purpose = purpose_from_db(&row.purpose)?;
        let attempt = u32::try_from(row.attempts).map_err(|_negative| {
            StoreError::Corrupt("email_outbox.attempts is negative".to_string())
        })? + 1;

        sqlx::query(
            "UPDATE email_outbox SET attempts = attempts + 1, next_attempt_at = $2 WHERE id = $1",
        )
        .bind(row.id)
        .bind(now + policy.retry_after(attempt))
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        sqlx::query(
            "INSERT INTO email_links (token_hash, user_id, purpose, email, created_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(link.0.as_slice())
        .bind(row.user_id)
        .bind(purpose_to_db(purpose))
        .bind(to.as_str())
        .bind(now)
        .bind(now + purpose.lifetime())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;

        tx.commit().await.map_err(store_error)?;
        Ok(Some(DueEmail {
            id: EmailId(row.id),
            user_id: UserId(row.user_id),
            to,
            purpose,
            attempt,
        }))
    }

    async fn finish_email(&self, id: EmailId, delivery: Delivery) -> Result<(), StoreError> {
        let status = match delivery {
            Delivery::Sent => "sent",
            Delivery::Failed => "failed",
        };
        finish(&self.pool, id.0, status).await
    }

    async fn delete_old_emails(
        &self,
        before: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let emails = sqlx::query("DELETE FROM email_outbox WHERE requested_at < $1")
            .bind(before)
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        let links = sqlx::query("DELETE FROM email_links WHERE expires_at <= $1")
            .bind(now)
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(emails.rows_affected() + links.rows_affected())
    }
}

/// Locks and returns the email that has been due the longest.
async fn next_due(
    tx: &mut PgConnection,
    now: OffsetDateTime,
    policy: &DeliveryPolicy,
) -> Result<Option<DueRow>, StoreError> {
    // SKIP LOCKED: several senders each take another email instead of waiting for one.
    sqlx::query_as(
        "SELECT o.id, o.user_id, o.purpose, o.attempts, u.email
         FROM email_outbox o JOIN users u ON u.id = o.user_id
         WHERE o.status = 'pending' AND o.next_attempt_at <= $1 AND o.attempts < $2
         ORDER BY o.next_attempt_at, o.id
         LIMIT 1
         FOR UPDATE OF o SKIP LOCKED",
    )
    .bind(now)
    .bind(i32::try_from(policy.max_attempts).unwrap_or(i32::MAX))
    .fetch_optional(tx)
    .await
    .map_err(store_error)
}

/// Ends the sending of an email, unless it was cancelled in the meantime.
async fn finish(db: impl PgExecutor<'_>, id: i64, status: &'static str) -> Result<(), StoreError> {
    sqlx::query("UPDATE email_outbox SET status = $2 WHERE id = $1 AND status = 'pending'")
        .bind(id)
        .bind(status)
        .execute(db)
        .await
        .map_err(store_error)?;
    Ok(())
}

/// Queues an email for a user whose row the transaction has locked.
pub(super) async fn queue(
    tx: &mut PgConnection,
    user_id: UserId,
    purpose: LinkPurpose,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    sqlx::query(
        "INSERT INTO email_outbox (user_id, purpose, requested_at, next_attempt_at)
         VALUES ($1, $2, $3, $3)",
    )
    .bind(user_id.0)
    .bind(purpose_to_db(purpose))
    .bind(now)
    .execute(tx)
    .await
    .map_err(store_error)?;
    Ok(())
}

/// Cancels the queued emails of the user with this purpose and deletes the links already sent.
///
/// The queue comes first: the update waits for a claim under way, so the delete finds the link
/// that claim stored. A cancelled email keeps counting toward the limit, because it may be on its
/// way already.
pub(super) async fn cancel(
    tx: &mut PgConnection,
    user_id: UserId,
    purpose: LinkPurpose,
) -> Result<(), StoreError> {
    sqlx::query(
        "UPDATE email_outbox SET status = 'cancelled'
         WHERE user_id = $1 AND purpose = $2 AND status = 'pending'",
    )
    .bind(user_id.0)
    .bind(purpose_to_db(purpose))
    .execute(&mut *tx)
    .await
    .map_err(store_error)?;
    sqlx::query("DELETE FROM email_links WHERE user_id = $1 AND purpose = $2")
        .bind(user_id.0)
        .bind(purpose_to_db(purpose))
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
    Ok(())
}
