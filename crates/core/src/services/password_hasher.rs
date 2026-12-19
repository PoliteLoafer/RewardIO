use crate::domain::password::{Password, PasswordHash};
use crate::errors::HashError;
use async_trait::async_trait;
use std::fmt;

/// The result of checking a password against a stored hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    /// The password matches. `needs_rehash` is set when the hash uses an older algorithm,
    /// parameters or pepper, and should be replaced while the plain password is at hand.
    Valid {
        needs_rehash: bool,
    },
    Invalid,
}

/// Hashes and checks passwords. Implementations do the CPU-heavy work off the async runtime.
#[async_trait]
pub trait PasswordHasher: Send + Sync + fmt::Debug {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError>;

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError>;

    /// Does the same work as [`verify`](Self::verify) against a hash of no account, so a sign-in
    /// for an unknown login takes as long as one for a known login.
    async fn verify_dummy(&self, password: &Password) -> Result<(), HashError>;
}
