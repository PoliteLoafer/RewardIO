#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RepositoryError {
    #[error("Infrastructure error: {0}")]
    Infrastructure(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Conflict: {0}")]
    Conflict(String),
    #[error("Validation error: {0}")]
    Validation(String),
}

/// Failures of a [`PasswordHasher`](crate::PasswordHasher).
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum HashError {
    /// Every hashing slot stayed taken for too long; the caller may retry later.
    #[error("password hashing is at capacity")]
    Busy,
    #[error("password hashing failed: {0}")]
    Failed(String),
}

/// Failures of [`AuthService`](crate::AuthService). The messages are safe to show to clients,
/// except those of `Internal` and `Repository`, which only go to the log.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum AuthError {
    #[error("{0}")]
    InvalidInput(String),
    #[error("Login or email is already taken")]
    AlreadyExists,
    /// Unknown login or wrong password: the two are never told apart.
    #[error("Invalid login or password")]
    InvalidCredentials,
    #[error("Account is blocked")]
    AccountBlocked,
    #[error("Current password is incorrect")]
    WrongCurrentPassword,
    #[error("Too many attempts, try again later")]
    TooManyAttempts { retry_after_secs: u64 },
    #[error("Server is busy, try again later")]
    Busy,
    #[error("Internal error: {0}")]
    Internal(String),
    #[error("Repository error: {0}")]
    Repository(#[from] RepositoryError),
}

impl From<HashError> for AuthError {
    fn from(error: HashError) -> Self {
        match error {
            HashError::Busy => Self::Busy,
            HashError::Failed(message) => Self::Internal(message),
        }
    }
}
