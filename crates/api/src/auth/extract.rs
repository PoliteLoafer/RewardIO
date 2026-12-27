use crate::http::ApiError;
use crate::state::AppState;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use rewardio_core::auth::User;

/// The signed-in user. A handler that takes this extractor answers 401 `Unauthorized` to any
/// request without a live session, before its own code runs.
#[derive(Clone, Debug)]
pub struct AuthUser(pub User);

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = state
            .session_cookie
            .read(&parts.headers)
            .ok_or_else(ApiError::unauthorized)?;
        let user = state.auth.authenticate(&token).await?;
        user.map(Self).ok_or_else(ApiError::unauthorized)
    }
}
