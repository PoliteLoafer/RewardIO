use crate::errors::{InfraError, map_sqlx_error};
use async_trait::async_trait;
use rewardio_core::{
    Account, NewUser, PasswordHash, RepositoryError, User, UserId, UserRepository, UserRole,
    UserStatus,
};
use sqlx::PgPool;
use std::sync::Arc;

/// `id, login, name, email, role, status`, in that order.
type UserRow = (i32, String, String, String, String, String);
/// A [`UserRow`] followed by `password_hash`.
type AccountRow = (i32, String, String, String, String, String, String);

#[derive(Debug)]
pub struct PostgresUserRepository {
    pool: Arc<PgPool>,
}

impl PostgresUserRepository {
    #[must_use]
    pub fn new(pool: Arc<PgPool>) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl UserRepository for PostgresUserRepository {
    async fn create(&self, user: NewUser) -> Result<User, RepositoryError> {
        // A plain INSERT: the unique constraints on login and email turn a taken one into a
        // conflict, and an existing account can never be overwritten.
        let row: UserRow = sqlx::query_as(
            "INSERT INTO users (login, name, email, role, status, password_hash)
             VALUES ($1, $2, $3, $4, 'active', $5)
             RETURNING id, login, name, email, role, status",
        )
        .bind(&user.login)
        .bind(&user.name)
        .bind(&user.email)
        .bind(role_to_db(user.role))
        .bind(user.password_hash.as_str())
        .fetch_one(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        user_from_row(row)
    }

    async fn find_by_id(&self, id: UserId) -> Result<Option<User>, RepositoryError> {
        let row: Option<UserRow> =
            sqlx::query_as("SELECT id, login, name, email, role, status FROM users WHERE id = $1")
                .bind(id.0)
                .fetch_optional(self.pool.as_ref())
                .await
                .map_err(map_sqlx_error)?;

        row.map(user_from_row).transpose()
    }

    async fn find_account_by_login(&self, login: &str) -> Result<Option<Account>, RepositoryError> {
        let row: Option<AccountRow> = sqlx::query_as(
            "SELECT id, login, name, email, role, status, password_hash
             FROM users WHERE login = $1",
        )
        .bind(login)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        row.map(account_from_row).transpose()
    }

    async fn find_account_by_id(&self, id: UserId) -> Result<Option<Account>, RepositoryError> {
        let row: Option<AccountRow> = sqlx::query_as(
            "SELECT id, login, name, email, role, status, password_hash
             FROM users WHERE id = $1",
        )
        .bind(id.0)
        .fetch_optional(self.pool.as_ref())
        .await
        .map_err(map_sqlx_error)?;

        row.map(account_from_row).transpose()
    }

    async fn replace_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<bool, RepositoryError> {
        let result =
            sqlx::query("UPDATE users SET password_hash = $3 WHERE id = $1 AND password_hash = $2")
                .bind(id.0)
                .bind(current.as_str())
                .bind(new.as_str())
                .execute(self.pool.as_ref())
                .await
                .map_err(map_sqlx_error)?;

        Ok(result.rows_affected() == 1)
    }
}

fn user_from_row((id, login, name, email, role, status): UserRow) -> Result<User, RepositoryError> {
    Ok(User {
        id: UserId(id),
        login,
        name,
        email,
        role: role_from_db(&role)?,
        status: status_from_db(&status)?,
    })
}

fn account_from_row(row: AccountRow) -> Result<Account, RepositoryError> {
    let (id, login, name, email, role, status, password_hash) = row;
    Ok(Account {
        user: user_from_row((id, login, name, email, role, status))?,
        password_hash: PasswordHash::new(password_hash),
    })
}

fn role_to_db(role: UserRole) -> &'static str {
    match role {
        UserRole::Admin => "admin",
        UserRole::User => "user",
    }
}

fn role_from_db(role: &str) -> Result<UserRole, RepositoryError> {
    match role {
        "admin" => Ok(UserRole::Admin),
        "user" => Ok(UserRole::User),
        other => {
            Err(InfraError::DataMapping(format!("unsupported user role value: {other}")).into())
        }
    }
}

fn status_from_db(status: &str) -> Result<UserStatus, RepositoryError> {
    match status {
        "active" => Ok(UserStatus::Active),
        "blocked" => Ok(UserStatus::Blocked),
        other => {
            Err(InfraError::DataMapping(format!("unsupported user status value: {other}")).into())
        }
    }
}
