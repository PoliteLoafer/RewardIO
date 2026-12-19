use rewardio_core::RepositoryError;

#[derive(Debug, thiserror::Error)]
pub enum InfraError {
    #[error("database error: {0}")]
    Database(#[from] sqlx::Error),
    #[error("data mapping error: {0}")]
    DataMapping(String),
}

impl From<InfraError> for RepositoryError {
    fn from(value: InfraError) -> Self {
        match value {
            InfraError::DataMapping(message) => RepositoryError::Validation(message),
            database @ InfraError::Database(_) => {
                RepositoryError::Infrastructure(database.to_string())
            }
        }
    }
}

/// PostgreSQL's SQLSTATE for `unique_violation`.
const UNIQUE_VIOLATION: &str = "23505";

/// Turns a sqlx error into a [`RepositoryError`]; a unique violation becomes `Conflict`.
pub(crate) fn map_sqlx_error(error: sqlx::Error) -> RepositoryError {
    if let sqlx::Error::Database(db_error) = &error
        && db_error.code().as_deref() == Some(UNIQUE_VIOLATION)
    {
        return RepositoryError::Conflict(db_error.message().to_string());
    }
    RepositoryError::from(InfraError::from(error))
}
