use super::dto::{
    ChangePasswordRequest, ForgotPasswordRequest, ResetPasswordRequest, SigninRequest,
    SignupRequest, UserResponse, VerifyEmailRequest,
};
use super::extract::AuthUser;
use crate::http::{ApiError, JsonBody};
use crate::state::AppState;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use rewardio_core::auth::Email;
use std::sync::Arc;

/// The `Set-Cookie` header of a response.
type SetCookie = [(HeaderName, HeaderValue); 1];

/// Creates an account. The verification email goes out in the background, and the user is not
/// signed in.
pub(super) async fn signup(
    State(state): State<AppState>,
    JsonBody(request): JsonBody<SignupRequest>,
) -> Result<(StatusCode, Json<UserResponse>), ApiError> {
    let user = state.auth.sign_up(request.try_into()?).await?;
    Ok((StatusCode::CREATED, Json(user.into())))
}

/// Checks the credentials and sets a new session cookie.
pub(super) async fn signin(
    State(state): State<AppState>,
    headers: HeaderMap,
    JsonBody(request): JsonBody<SigninRequest>,
) -> Result<(SetCookie, Json<UserResponse>), ApiError> {
    let signed_in = state
        .auth
        .sign_in(&request.login, &request.password)
        .await?;

    // A session the browser still holds is ended rather than left behind.
    if let Some(previous) = state.session_cookie.read(&headers)
        && let Err(error) = state.auth.sign_out(&previous).await
    {
        tracing::warn!(error = %error, "could not end the previous session");
    }

    let cookie = state.session_cookie.set(&signed_in.token);
    Ok((set_cookie(cookie), Json(signed_in.user.into())))
}

pub(super) async fn me(AuthUser(user): AuthUser) -> Json<UserResponse> {
    Json(user.into())
}

/// Ends the caller's session, if any, and deletes the cookie.
pub(super) async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<(StatusCode, SetCookie), ApiError> {
    if let Some(token) = state.session_cookie.read(&headers) {
        // On an error the cookie stays, so the client knows the session may still be live.
        state.auth.sign_out(&token).await?;
    }
    Ok((
        StatusCode::NO_CONTENT,
        set_cookie(state.session_cookie.clear()),
    ))
}

/// Ends every session of the caller, on all devices.
pub(super) async fn logout_all(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<(StatusCode, SetCookie), ApiError> {
    state.auth.sign_out_everywhere(user.id).await?;
    Ok((
        StatusCode::NO_CONTENT,
        set_cookie(state.session_cookie.clear()),
    ))
}

/// Changes the caller's password. Every other session ends; this one gets a new cookie.
pub(super) async fn change_password(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    JsonBody(request): JsonBody<ChangePasswordRequest>,
) -> Result<(StatusCode, SetCookie), ApiError> {
    let token = state
        .auth
        .change_password(&user, &request.current_password, request.new_password)
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        set_cookie(state.session_cookie.set(&token)),
    ))
}

/// Marks the email of the link's user as verified. No session is needed: the link may be opened
/// on another device.
pub(super) async fn verify_email(
    State(state): State<AppState>,
    JsonBody(request): JsonBody<VerifyEmailRequest>,
) -> Result<StatusCode, ApiError> {
    state.auth.verify_email(&request.token).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Queues another verification email for the caller.
pub(super) async fn send_verification_email(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Result<StatusCode, ApiError> {
    state.auth.send_verification_email(&user).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Emails a reset link if an account has the address. Neither the answer nor the time it takes
/// says whether one does: the work goes on after the response.
pub(super) async fn forgot_password(
    State(state): State<AppState>,
    JsonBody(request): JsonBody<ForgotPasswordRequest>,
) -> Result<StatusCode, ApiError> {
    let email = Email::parse(&request.email)?;
    let auth = Arc::clone(&state.auth);
    state.background.spawn(async move {
        if let Err(error) = auth.request_password_reset(&email).await {
            tracing::error!(error = %error, "could not queue a password reset email");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// Sets a new password with a reset link. Every session of the user ends, and no new one starts:
/// the user signs in with the new password.
pub(super) async fn reset_password(
    State(state): State<AppState>,
    JsonBody(request): JsonBody<ResetPasswordRequest>,
) -> Result<StatusCode, ApiError> {
    state
        .auth
        .reset_password(&request.token, request.new_password)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn set_cookie(cookie: HeaderValue) -> SetCookie {
    [(header::SET_COOKIE, cookie)]
}
