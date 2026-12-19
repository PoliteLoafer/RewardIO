use crate::auth::handlers::map_auth_error;
use crate::error::error_response;
use crate::state::AppState;
use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::Response;
use rewardio_core::User;

/// The signed-in user. A handler that takes this extractor answers 401 `Unauthorized` to any
/// request without a live session, before its own code runs.
#[derive(Clone, Debug)]
pub struct AuthUser(pub User);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Response> {
        let Some(token) = state.session_cookie.read(&parts.headers) else {
            return Err(unauthorized());
        };
        match state.auth_service.authenticate(&token).await {
            Ok(Some(user)) => Ok(Self(user)),
            Ok(None) => Err(unauthorized()),
            Err(error) => Err(map_auth_error(&error)),
        }
    }
}

fn unauthorized() -> Response {
    error_response(StatusCode::UNAUTHORIZED, "Unauthorized")
}
