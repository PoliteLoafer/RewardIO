//! Between the rows of the auth tables and the domain types.

use rewardio_core::StoreError;
use rewardio_core::auth::{
    Account, DisplayName, Email, LinkPurpose, Login, PasswordHash, PasswordVersion, User, UserId,
    UserRole, UserStatus,
};
use sqlx::FromRow;

/// The columns of `users` that a [`UserRow`] reads. `u` is the alias the query gives the table.
macro_rules! user_columns {
    () => {
        "u.id, u.login, u.name, u.email, u.email_verified_at IS NOT NULL AS email_verified, \
         u.role, u.status"
    };
}
pub(super) use user_columns;

#[derive(FromRow)]
pub(super) struct UserRow {
    id: i32,
    login: String,
    name: String,
    email: String,
    email_verified: bool,
    role: String,
    status: String,
}

impl TryFrom<UserRow> for User {
    type Error = StoreError;

    fn try_from(row: UserRow) -> Result<Self, StoreError> {
        let id = row.id;
        let unreadable =
            |column: &str| StoreError::Corrupt(format!("users.{column} of user {id} is not valid"));
        Ok(Self {
            id: UserId(id),
            login: Login::parse(&row.login).map_err(|_invalid| unreadable("login"))?,
            name: DisplayName::parse(&row.name).map_err(|_invalid| unreadable("name"))?,
            email: Email::parse(&row.email).map_err(|_invalid| unreadable("email"))?,
            email_verified: row.email_verified,
            role: role_from_db(&row.role).ok_or_else(|| unreadable("role"))?,
            status: status_from_db(&row.status).ok_or_else(|| unreadable("status"))?,
        })
    }
}

/// A [`UserRow`] with `password_hash` and `password_version`.
#[derive(FromRow)]
pub(super) struct AccountRow {
    #[sqlx(flatten)]
    user: UserRow,
    password_hash: String,
    password_version: i32,
}

impl TryFrom<AccountRow> for Account {
    type Error = StoreError;

    fn try_from(row: AccountRow) -> Result<Self, StoreError> {
        Ok(Self {
            user: row.user.try_into()?,
            password_hash: PasswordHash::new(row.password_hash),
            password_version: PasswordVersion(row.password_version),
        })
    }
}

pub(super) fn role_to_db(role: UserRole) -> &'static str {
    match role {
        UserRole::Admin => "admin",
        UserRole::User => "user",
    }
}

fn role_from_db(role: &str) -> Option<UserRole> {
    match role {
        "admin" => Some(UserRole::Admin),
        "user" => Some(UserRole::User),
        _ => None,
    }
}

fn status_from_db(status: &str) -> Option<UserStatus> {
    match status {
        "active" => Some(UserStatus::Active),
        "blocked" => Some(UserStatus::Blocked),
        _ => None,
    }
}

pub(super) fn purpose_to_db(purpose: LinkPurpose) -> &'static str {
    match purpose {
        LinkPurpose::VerifyEmail => "verify_email",
        LinkPurpose::ResetPassword => "reset_password",
    }
}

pub(super) fn purpose_from_db(purpose: &str) -> Result<LinkPurpose, StoreError> {
    match purpose {
        "verify_email" => Ok(LinkPurpose::VerifyEmail),
        "reset_password" => Ok(LinkPurpose::ResetPassword),
        other => Err(StoreError::Corrupt(format!("unknown link purpose {other}"))),
    }
}
