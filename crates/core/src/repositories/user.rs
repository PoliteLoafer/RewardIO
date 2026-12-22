use crate::domain::password::PasswordHash;
use crate::domain::user::{Account, NewUser, User, UserId};
use crate::errors::RepositoryError;
use async_trait::async_trait;
use std::fmt;
use time::OffsetDateTime;

#[async_trait]
pub trait UserRepository: Send + Sync + fmt::Debug {
    /// Stores a new user. A login or email that is already taken is
    /// [`RepositoryError::Conflict`]; an existing user is never overwritten.
    async fn create(&self, user: NewUser) -> Result<User, RepositoryError>;

    async fn find_by_id(&self, id: UserId) -> Result<Option<User>, RepositoryError>;

    /// Looks up a normalized email.
    async fn find_by_email(&self, email: &str) -> Result<Option<User>, RepositoryError>;

    /// Looks up a normalized login.
    async fn find_account_by_login(&self, login: &str) -> Result<Option<Account>, RepositoryError>;

    async fn find_account_by_id(&self, id: UserId) -> Result<Option<Account>, RepositoryError>;

    /// Replaces the password hash only if it is still `current`, and returns whether it did. The
    /// check keeps two concurrent changes (or a change and a rehash) from undoing each other.
    async fn replace_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<bool, RepositoryError>;

    /// Sets the password hash whatever it was, for a reset: the user no longer knows the old
    /// password.
    async fn set_password_hash(
        &self,
        id: UserId,
        new: &PasswordHash,
    ) -> Result<(), RepositoryError>;

    /// Marks the email as verified at `at`, only if the user's email is still `email`, and
    /// returns whether the user has that email. An email verified before keeps its first time.
    async fn mark_email_verified(
        &self,
        id: UserId,
        email: &str,
        at: OffsetDateTime,
    ) -> Result<bool, RepositoryError>;
}
