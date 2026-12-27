use super::ApiError;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;

/// A JSON request body. Unlike [`Json`], it answers a body it cannot read with the API's own error
/// format.
#[derive(Clone, Copy, Debug)]
pub struct JsonBody<T>(pub T);

impl<S, T> FromRequest<S> for JsonBody<T>
where
    S: Send + Sync,
    Json<T>: FromRequest<S, Rejection = JsonRejection>,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(body)) => Ok(Self(body)),
            Err(rejection) => Err(body_error(rejection.status())),
        }
    }
}

/// The messages are fixed: the parser's own can quote the body, and a body may hold a password.
fn body_error(status: StatusCode) -> ApiError {
    let message = match status {
        StatusCode::PAYLOAD_TOO_LARGE => "Request body is too large",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "Request body must be application/json",
        StatusCode::UNPROCESSABLE_ENTITY => {
            "Request body has a missing field or a field of the wrong type"
        }
        _ => "Request body is not valid JSON",
    };
    ApiError::new(status, message)
}
