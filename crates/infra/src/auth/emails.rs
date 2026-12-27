use crate::errors::map_sqlx_error;
use async_trait::async_trait;
use rewardio_core::{
    Admission, EMAIL_LINK_WINDOW, EmailLink, EmailLinkPolicy, EmailLinkRepository, LinkPurpose,
    RepositoryError, TokenHash, UserId,
};
use sqlx::PgPool;
use std::sync::Arc;
use time::OffsetDateTime;

/// `user_id, email, created_at, expires_at`, in that order.
type LinkRow = (i32, String, OffsetDateTime, OffsetDateTime);

#[derive(Debug)]
pub struct PostgresEmailLinkRepository {
    pool: Arc<PgPool>,
}

impl PostgresEmailLinkRepository {
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl EmailLinkRepository for PostgresEmailLinkRepository {
    async fn issue(
        &self,
        link: &EmailLink,
        policy: &EmailLinkPolicy,
    ) -> Result<Admission, RepositoryError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_error)?;

        // Locking the user's row makes concurrent requests for the same user wait for each
        // other, so each one sees the links of the ones before. `NO KEY UPDATE` leaves inserts
        // that reference the user (a new session) free to go on.
        let user: Option<i32> =
            sqlx::query_scalar("SELECT id FROM users WHERE id = $1 FOR NO KEY UPDATE")
                .bind(link.user_id.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(map_sqlx_error)?;
        if user.is_none() {
            return Err(RepositoryError::NotFound(format!(
                "user {}",
                link.user_id.0
            )));
        }

        let sent: Vec<OffsetDateTime> = sqlx::query_scalar(
            "SELECT created_at FROM email_links
             WHERE user_id = $1 AND purpose = $2 AND created_at > $3",
        )
        .bind(link.user_id.0)
        .bind(purpose_to_db(link.purpose))
        .bind(link.created_at - EMAIL_LINK_WINDOW)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx_error)?;

        let admission = policy.admit(&sent, link.created_at);
        if admission == Admission::Allowed {
            sqlx::query(
                "INSERT INTO email_links
                     (token_hash, user_id, purpose, email, created_at, expires_at)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(link.token_hash.0.as_slice())
            .bind(link.user_id.0)
            .bind(purpose_to_db(link.purpose))
            .bind(&link.email)
            .bind(link.created_at)
            .bind(link.expires_at)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_error)?;
        }

        tx.commit().await.map_err(map_sqlx_error)?;
        Ok(admission)
    }

    async fn find(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError> {
        let row: Option<LinkRow> = sqlx::query_as(
            "SELECT user_id, email, created_at, expires_at FROM email_links
             WHERE token_hash = $1 AND purpose = $2",
        )
        .bind(token_hash.0.as_slice())
        .bind(purpose_to_db(purpose))
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        Ok(row.map(|row| link_from_row(*token_hash, purpose, row)))
    }

    async fn take(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError> {
        // One statement: of two concurrent calls, the second finds the row already gone.
        let row: Option<LinkRow> = sqlx::query_as(
            "DELETE FROM email_links WHERE token_hash = $1 AND purpose = $2
             RETURNING user_id, email, created_at, expires_at",
        )
        .bind(token_hash.0.as_slice())
        .bind(purpose_to_db(purpose))
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        Ok(row.map(|row| link_from_row(*token_hash, purpose, row)))
    }

    async fn delete_for_user(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
    ) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM email_links WHERE user_id = $1 AND purpose = $2")
            .bind(user_id.0)
            .bind(purpose_to_db(purpose))
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(())
    }

    async fn delete_created_before(&self, before: OffsetDateTime) -> Result<u64, RepositoryError> {
        let result = sqlx::query("DELETE FROM email_links WHERE created_at < $1")
            .bind(before)
            .execute(self.pool.as_ref())
            .await
            .map_err(map_sqlx_error)?;
        Ok(result.rows_affected())
    }
}

fn link_from_row(token_hash: TokenHash, purpose: LinkPurpose, row: LinkRow) -> EmailLink {
    let (user_id, email, created_at, expires_at) = row;
    EmailLink {
        token_hash,
        user_id: UserId(user_id),
        purpose,
        email,
        created_at,
        expires_at,
    }
}

fn purpose_to_db(purpose: LinkPurpose) -> &'static str {
    match purpose {
        LinkPurpose::VerifyEmail => "verify_email",
        LinkPurpose::ResetPassword => "reset_password",
    }
}
