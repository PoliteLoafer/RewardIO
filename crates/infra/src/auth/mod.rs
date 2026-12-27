//! The adapters of the auth feature.

mod accounts;
mod argon2;
mod emails;
mod login_attempts;
mod rows;
mod sessions;
mod smtp;

pub use argon2::{Argon2Hasher, HashCost, Pepper};
pub use smtp::{MailSettings, SmtpMailer};

use sqlx::PgPool;

/// The auth storage in PostgreSQL. Each storage trait of `rewardio_core::auth` is implemented in a
/// file of its own.
///
/// A method that touches several tables runs in one transaction, and locks the user's row before
/// anything else of that user. Concurrent use cases for one user then wait for each other instead
/// of deadlocking.
#[derive(Clone, Debug)]
pub struct PostgresAuthStore {
    pool: PgPool,
}

impl PostgresAuthStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}
