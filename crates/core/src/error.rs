//! Errors that every feature shares.

/// Input that breaks a rule. The message is written for the user and never repeats the input.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
#[error("{0}")]
pub struct InvalidInput(String);

impl InvalidInput {
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

/// Failures of a storage trait. The messages are for the log only.
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum StoreError {
    /// A value that must be unique is taken.
    #[error("conflict: {0}")]
    Conflict(String),
    /// A stored value is not one the domain knows.
    #[error("unreadable stored data: {0}")]
    Corrupt(String),
    /// The storage could not be reached or refused the request.
    #[error("storage failure: {0}")]
    Unavailable(String),
}
