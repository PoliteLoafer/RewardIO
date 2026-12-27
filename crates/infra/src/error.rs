use rewardio_core::StoreError;

/// PostgreSQL's SQLSTATE for `unique_violation`.
const UNIQUE_VIOLATION: &str = "23505";

/// Turns a sqlx error into a [`StoreError`]; a unique violation becomes `Conflict`.
#[expect(
    clippy::needless_pass_by_value,
    reason = "used as `.map_err(store_error)`, which passes the error by value"
)]
pub(crate) fn store_error(error: sqlx::Error) -> StoreError {
    if let sqlx::Error::Database(db_error) = &error
        && db_error.code().as_deref() == Some(UNIQUE_VIOLATION)
    {
        return StoreError::Conflict(db_error.message().to_string());
    }
    StoreError::Unavailable(error.to_string())
}
