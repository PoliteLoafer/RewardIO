use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rewardio_core::InvalidInput;
use serde::Serialize;
use std::borrow::Cow;
use std::fmt;

/// An error response: a status, `{ "error": "<message>" }` and, for some, `Retry-After`.
///
/// Handlers return `Result<_, ApiError>`. A feature turns its service errors into this type with a
/// `From` implementation, as `auth/error.rs` does, so handlers can use `?`.
#[derive(Debug)]
pub struct ApiError {
    status: StatusCode,
    message: Cow<'static, str>,
    retry_after_secs: Option<u64>,
}

#[derive(Serialize)]
struct ErrorBody {
    error: Cow<'static, str>,
}

impl ApiError {
    /// `message` goes to the client.
    #[must_use]
    pub fn new(status: StatusCode, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after_secs: None,
        }
    }

    /// Tells the client how long to wait before it tries again.
    #[must_use]
    pub fn with_retry_after(mut self, secs: u64) -> Self {
        self.retry_after_secs = Some(secs);
        self
    }

    /// A failure on the server's side: `error` goes to the log, and the client learns nothing
    /// about it.
    #[must_use]
    pub fn internal(error: &impl fmt::Display) -> Self {
        tracing::error!(error = %error, "request failed");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
    }

    #[must_use]
    pub fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "Unauthorized")
    }
}

impl From<InvalidInput> for ApiError {
    fn from(error: InvalidInput) -> Self {
        Self::new(StatusCode::BAD_REQUEST, error.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(ErrorBody {
            error: self.message,
        });
        let mut response = (self.status, body).into_response();
        if let Some(secs) = self.retry_after_secs {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}
