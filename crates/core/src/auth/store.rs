//! What the auth service needs from storage.
//!
//! The methods follow the use cases, not the tables: whatever has to happen together is one
//! method, and an implementation does it in one transaction. A service that put the steps
//! together itself could be interrupted between them.
//!
//! `rewardio-testing` has contract tests that every implementation passes.

use super::account::{Account, Email, Login, NewAccount, User, UserId};
use super::email::{Delivery, DeliveryPolicy, DueEmail, EmailId, EmailLimits, LinkPurpose};
use super::lockout::{Admission, LockoutPolicy};
use super::password::{PasswordHash, PasswordVersion};
use super::session::Session;
use super::token::TokenHash;
use crate::error::StoreError;
use async_trait::async_trait;
use std::fmt;
use time::OffsetDateTime;

/// A password change to store.
#[derive(Debug)]
pub struct PasswordChange<'a> {
    /// The version the current password was checked against.
    pub current_version: PasswordVersion,
    pub new_hash: &'a PasswordHash,
    /// The session that stays signed in, for the user whose password changes.
    pub session: &'a Session,
}

/// Accounts, their passwords, and the links that prove who owns an address.
#[async_trait]
pub trait AccountStore: Send + Sync + fmt::Debug {
    /// Stores a new account and queues its verification email. A login or email that is taken is
    /// [`StoreError::Conflict`]; an existing account is never overwritten.
    async fn create_account(
        &self,
        account: &NewAccount,
        now: OffsetDateTime,
    ) -> Result<User, StoreError>;

    async fn find_account(&self, id: UserId) -> Result<Option<Account>, StoreError>;

    async fn find_account_by_login(&self, login: &Login) -> Result<Option<Account>, StoreError>;

    async fn find_user_by_email(&self, email: &Email) -> Result<Option<User>, StoreError>;

    /// The user a live link was sent to, if they still have that address. The link stays usable.
    async fn find_link_user(
        &self,
        link: &TokenHash,
        purpose: LinkPurpose,
        now: OffsetDateTime,
    ) -> Result<Option<User>, StoreError>;

    /// Replaces the hash of an unchanged password, unless it is no longer `current`.
    async fn upgrade_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<(), StoreError>;

    /// Sets a new password, ends every session of the user, cancels their reset emails and links,
    /// and starts `change.session`. If the password is no longer at `change.current_version` or
    /// the user is blocked, it changes nothing and returns `false`.
    async fn change_password(&self, change: PasswordChange<'_>) -> Result<bool, StoreError>;

    /// Uses up a live reset link: sets a new password, marks the email as verified, ends every
    /// session of the user, cancels their emails and links, and forgets their failed sign-ins. If
    /// the link does not work (any more) or the user is blocked, it changes nothing and returns
    /// `false`.
    async fn reset_password(
        &self,
        link: &TokenHash,
        new_hash: &PasswordHash,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError>;

    /// Uses up a live verification link: marks the email as verified and cancels the user's other
    /// verification emails and links. Returns the user, or `None` if the link does not work.
    async fn verify_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
    ) -> Result<Option<UserId>, StoreError>;
}

#[async_trait]
pub trait SessionStore: Send + Sync + fmt::Debug {
    /// Starts a session, only if the user is active and their password is still at `version`.
    /// Returns whether it did.
    async fn open_session(
        &self,
        session: &Session,
        version: PasswordVersion,
    ) -> Result<bool, StoreError>;

    /// Looks up a session, live or not, with its user.
    async fn find_session(
        &self,
        token_hash: &TokenHash,
    ) -> Result<Option<(Session, User)>, StoreError>;

    /// Sets `last_seen_at`.
    async fn touch_session(
        &self,
        token_hash: &TokenHash,
        at: OffsetDateTime,
    ) -> Result<(), StoreError>;

    /// Ends a session. An unknown one is not an error.
    async fn end_session(&self, token_hash: &TokenHash) -> Result<(), StoreError>;

    async fn end_sessions_of(&self, user_id: UserId) -> Result<(), StoreError>;

    /// Deletes the sessions that expired by `now` or have not been used since `idle_since`, and
    /// returns how many there were.
    async fn delete_expired_sessions(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, StoreError>;
}

/// Failed sign-ins, counted for every login typed, whether or not an account has it.
#[async_trait]
pub trait LoginAttemptStore: Send + Sync + fmt::Debug {
    /// Applies [`LockoutPolicy::admit`] to the stored attempts of `login` (none stored counts as
    /// zero) and stores the result. Concurrent attempts are each counted.
    async fn admit_attempt(
        &self,
        login: &Login,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, StoreError>;

    /// Takes back an admitted attempt that never got to check a password, as
    /// [`LoginAttempts::withdraw_one`](super::LoginAttempts::withdraw_one) says.
    async fn withdraw_attempt(&self, login: &Login) -> Result<(), StoreError>;

    /// Forgets the attempts of `login` after a successful sign-in.
    async fn reset_attempts(&self, login: &Login) -> Result<(), StoreError>;

    /// Deletes the attempts of logins with no attempt since `before`, and returns how many.
    async fn delete_stale_attempts(&self, before: OffsetDateTime) -> Result<u64, StoreError>;
}

/// The queue of emails to send (a transactional outbox), and the links in them.
///
/// A queued email holds no token. The token is made when the email is sent, and only its hash is
/// stored then, so a leaked database opens no link.
#[async_trait]
pub trait EmailStore: Send + Sync + fmt::Debug {
    /// Applies [`EmailLimits::admit`] to the emails of the same user and purpose that were not
    /// given up, and queues a new one if it is allowed. Concurrent requests cannot get past the
    /// limit.
    async fn queue_email(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
        now: OffsetDateTime,
        limits: &EmailLimits,
    ) -> Result<Admission, StoreError>;

    /// Takes the next email that is due, stores `link` as the link it will carry, and schedules
    /// the next attempt in case this one never reports back. Two callers never get the same
    /// attempt.
    async fn claim_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
        policy: &DeliveryPolicy,
    ) -> Result<Option<DueEmail>, StoreError>;

    /// Records how the sending ended, so that it is not tried again.
    async fn finish_email(&self, id: EmailId, delivery: Delivery) -> Result<(), StoreError>;

    /// Deletes the emails requested before `before` and the links that expired by `now`, and
    /// returns how many there were in all.
    async fn delete_old_emails(
        &self,
        before: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<u64, StoreError>;
}

/// Everything the auth service stores. One value implements all of it, because the use cases reach
/// across accounts, sessions, attempts and emails.
pub trait AuthStore: AccountStore + SessionStore + LoginAttemptStore + EmailStore {}

impl<T: AccountStore + SessionStore + LoginAttemptStore + EmailStore> AuthStore for T {}
