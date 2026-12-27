use crate::http::ApiError;
use axum::http::StatusCode;
use rewardio_core::auth::AuthError;

/// How long a client should wait when password hashing is at capacity.
const BUSY_RETRY_AFTER_SECS: u64 = 5;

/// The HTTP answer to each [`AuthError`].
impl From<AuthError> for ApiError {
    fn from(error: AuthError) -> Self {
        let status = match &error {
            AuthError::InvalidInput(_) | AuthError::InvalidLink => StatusCode::BAD_REQUEST,
            AuthError::InvalidCredentials => StatusCode::UNAUTHORIZED,
            // The session is fine, so these are not a 401.
            AuthError::AccountBlocked | AuthError::WrongCurrentPassword => StatusCode::FORBIDDEN,
            AuthError::AlreadyExists | AuthError::EmailAlreadyVerified => StatusCode::CONFLICT,
            AuthError::TooManyAttempts { retry_after_secs } => {
                return Self::new(StatusCode::TOO_MANY_REQUESTS, error.to_string())
                    .with_retry_after(*retry_after_secs);
            }
            AuthError::Busy => {
                return Self::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string())
                    .with_retry_after(BUSY_RETRY_AFTER_SECS);
            }
            AuthError::Internal(_) | AuthError::Store(_) => return Self::internal(&error),
        };
        Self::new(status, error.to_string())
    }
}
