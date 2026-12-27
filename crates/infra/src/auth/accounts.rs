use super::PostgresAuthStore;
use super::emails;
use super::rows::{AccountRow, UserRow, purpose_to_db, role_to_db, user_columns};
use super::sessions;
use crate::error::store_error;
use async_trait::async_trait;
use rewardio_core::StoreError;
use rewardio_core::auth::{
    Account, AccountStore, Email, LinkPurpose, Login, NewAccount, PasswordChange, PasswordHash,
    TokenHash, User, UserId,
};
use sqlx::PgConnection;
use time::OffsetDateTime;

#[async_trait]
impl AccountStore for PostgresAuthStore {
    async fn create_account(
        &self,
        account: &NewAccount,
        now: OffsetDateTime,
    ) -> Result<User, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;

        // A plain INSERT: the unique constraints on login and email turn a taken one into a
        // conflict, and an existing account can never be overwritten.
        let row: UserRow = sqlx::query_as(concat!(
            "INSERT INTO users AS u (login, name, email, role, status, password_hash)
             VALUES ($1, $2, $3, $4, 'active', $5)
             RETURNING ",
            user_columns!()
        ))
        .bind(account.login.as_str())
        .bind(account.name.as_str())
        .bind(account.email.as_str())
        .bind(role_to_db(account.role))
        .bind(account.password_hash.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(store_error)?;
        let user = User::try_from(row)?;
        emails::queue(&mut tx, user.id, LinkPurpose::VerifyEmail, now).await?;

        tx.commit().await.map_err(store_error)?;
        Ok(user)
    }

    async fn find_account(&self, id: UserId) -> Result<Option<Account>, StoreError> {
        let row: Option<AccountRow> = sqlx::query_as(concat!(
            "SELECT ",
            user_columns!(),
            ", u.password_hash, u.password_version FROM users u WHERE u.id = $1"
        ))
        .bind(id.0)
        .fetch_optional(&self.pool)
        .await
        .map_err(store_error)?;
        row.map(Account::try_from).transpose()
    }

    async fn find_account_by_login(&self, login: &Login) -> Result<Option<Account>, StoreError> {
        let row: Option<AccountRow> = sqlx::query_as(concat!(
            "SELECT ",
            user_columns!(),
            ", u.password_hash, u.password_version FROM users u WHERE u.login = $1"
        ))
        .bind(login.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(store_error)?;
        row.map(Account::try_from).transpose()
    }

    async fn find_user_by_email(&self, email: &Email) -> Result<Option<User>, StoreError> {
        let row: Option<UserRow> = sqlx::query_as(concat!(
            "SELECT ",
            user_columns!(),
            " FROM users u WHERE u.email = $1"
        ))
        .bind(email.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(store_error)?;
        row.map(User::try_from).transpose()
    }

    async fn find_link_user(
        &self,
        link: &TokenHash,
        purpose: LinkPurpose,
        now: OffsetDateTime,
    ) -> Result<Option<User>, StoreError> {
        let row: Option<UserRow> = sqlx::query_as(concat!(
            "SELECT ",
            user_columns!(),
            " FROM email_links l
              JOIN users u ON u.id = l.user_id AND u.email = l.email
              WHERE l.token_hash = $1 AND l.purpose = $2 AND l.expires_at > $3"
        ))
        .bind(link.0.as_slice())
        .bind(purpose_to_db(purpose))
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(store_error)?;
        row.map(User::try_from).transpose()
    }

    async fn upgrade_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE users SET password_hash = $3 WHERE id = $1 AND password_hash = $2")
            .bind(id.0)
            .bind(current.as_str())
            .bind(new.as_str())
            .execute(&self.pool)
            .await
            .map_err(store_error)?;
        Ok(())
    }

    async fn change_password(&self, change: PasswordChange<'_>) -> Result<bool, StoreError> {
        let user_id = change.session.user_id;
        let mut tx = self.pool.begin().await.map_err(store_error)?;

        // First, because it locks the user's row: a sign-in on the old password either has its
        // session stored by now, and loses it below, or waits here and finds a new version.
        let updated = sqlx::query(
            "UPDATE users SET password_hash = $3, password_version = password_version + 1
             WHERE id = $1 AND password_version = $2 AND status = 'active'",
        )
        .bind(user_id.0)
        .bind(change.current_version.0)
        .bind(change.new_hash.as_str())
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        if updated.rows_affected() == 0 {
            return Ok(false);
        }

        sessions::delete_all(&mut *tx, user_id).await?;
        emails::cancel(&mut tx, user_id, LinkPurpose::ResetPassword).await?;
        sessions::insert(&mut *tx, change.session).await?;

        tx.commit().await.map_err(store_error)?;
        Ok(true)
    }

    async fn reset_password(
        &self,
        link: &TokenHash,
        new_hash: &PasswordHash,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;
        let purpose = LinkPurpose::ResetPassword;
        let Some(user_id) = lock_link_user(&mut tx, link, purpose, now).await? else {
            return Ok(false);
        };

        let login: Option<String> = sqlx::query_scalar(
            "UPDATE users
             SET password_hash = $2, password_version = password_version + 1,
                 email_verified_at = COALESCE(email_verified_at, $3)
             WHERE id = $1 AND status = 'active'
             RETURNING login",
        )
        .bind(user_id.0)
        .bind(new_hash.as_str())
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(store_error)?;
        let Some(login) = login else {
            return Ok(false);
        };

        sessions::delete_all(&mut *tx, user_id).await?;
        emails::cancel(&mut tx, user_id, LinkPurpose::ResetPassword).await?;
        // The link reached the mailbox, which is all a verification link proves.
        emails::cancel(&mut tx, user_id, LinkPurpose::VerifyEmail).await?;
        // The owner has proven who they are; a lock left by someone guessing must not keep them
        // out.
        sqlx::query("DELETE FROM login_attempts WHERE login_key = $1")
            .bind(login)
            .execute(&mut *tx)
            .await
            .map_err(store_error)?;

        tx.commit().await.map_err(store_error)?;
        Ok(true)
    }

    async fn verify_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
    ) -> Result<Option<UserId>, StoreError> {
        let mut tx = self.pool.begin().await.map_err(store_error)?;
        let purpose = LinkPurpose::VerifyEmail;
        let Some(user_id) = lock_link_user(&mut tx, link, purpose, now).await? else {
            return Ok(None);
        };

        sqlx::query(
            "UPDATE users SET email_verified_at = COALESCE(email_verified_at, $2) WHERE id = $1",
        )
        .bind(user_id.0)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(store_error)?;
        emails::cancel(&mut tx, user_id, purpose).await?;

        tx.commit().await.map_err(store_error)?;
        Ok(Some(user_id))
    }
}

/// Locks the user of a link, and returns them if the link is live and they still have the address
/// it went to.
///
/// The link is looked at again once the user's row is locked: of two requests with one link, the
/// second waits for the first and then finds the link gone.
async fn lock_link_user(
    tx: &mut PgConnection,
    link: &TokenHash,
    purpose: LinkPurpose,
    now: OffsetDateTime,
) -> Result<Option<UserId>, StoreError> {
    sqlx::query(
        "SELECT id FROM users
         WHERE id = (SELECT user_id FROM email_links WHERE token_hash = $1)
         FOR NO KEY UPDATE",
    )
    .bind(link.0.as_slice())
    .execute(&mut *tx)
    .await
    .map_err(store_error)?;

    let user_id: Option<i32> = sqlx::query_scalar(
        "SELECT u.id FROM email_links l
         JOIN users u ON u.id = l.user_id AND u.email = l.email
         WHERE l.token_hash = $1 AND l.purpose = $2 AND l.expires_at > $3",
    )
    .bind(link.0.as_slice())
    .bind(purpose_to_db(purpose))
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(store_error)?;
    Ok(user_id.map(UserId))
}
