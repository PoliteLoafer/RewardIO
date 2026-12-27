use crate::auth::dtos::{
    ChangePasswordRequest, ForgotPasswordRequest, ResetPasswordRequest, SigninRequest,
    SignupRequest, UserResponse, VerifyEmailRequest,
};
use crate::auth::extract::AuthUser;
use crate::error::{error_response, with_retry_after};
use crate::state::AppState;
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use rewardio_core::AuthError;

/// How long a client should wait when password hashing is at capacity.
const BUSY_RETRY_AFTER_SECS: u64 = 5;

/// Creates an account and emails a verification link. It does not sign the user in.
pub async fn signup(State(state): State<AppState>, Json(request): Json<SignupRequest>) -> Response {
    match state.auth_service.sign_up(request.into()).await {
        Ok(user) => (StatusCode::CREATED, Json(UserResponse::from(user))).into_response(),
        Err(error) => map_auth_error(&error),
    }
}

/// Checks the credentials and sets a new session cookie.
pub async fn signin(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<SigninRequest>,
) -> Response {
    let signed_in = match state
        .auth_service
        .sign_in(&request.login, &request.password)
        .await
    {
        Ok(signed_in) => signed_in,
        Err(error) => return map_auth_error(&error),
    };

    // A session the browser still holds is ended rather than left behind.
    if let Some(previous) = state.session_cookie.read(&headers)
        && let Err(error) = state.auth_service.sign_out(&previous).await
    {
        tracing::warn!(error = %error, "could not end the previous session");
    }

    let response = (StatusCode::OK, Json(UserResponse::from(signed_in.user))).into_response();
    with_cookie(response, state.session_cookie.set(&signed_in.token))
}

pub async fn me(AuthUser(user): AuthUser) -> Response {
    (StatusCode::OK, Json(UserResponse::from(user))).into_response()
}

/// Ends the caller's session, if any, and deletes the cookie.
pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = state.session_cookie.read(&headers)
        && let Err(error) = state.auth_service.sign_out(&token).await
    {
        // The cookie stays, so the client knows the session may still be live.
        return map_auth_error(&error);
    }
    with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        state.session_cookie.clear(),
    )
}

/// Ends every session of the caller, on all devices.
pub async fn logout_all(State(state): State<AppState>, AuthUser(user): AuthUser) -> Response {
    if let Err(error) = state.auth_service.sign_out_everywhere(user.id).await {
        return map_auth_error(&error);
    }
    with_cookie(
        StatusCode::NO_CONTENT.into_response(),
        state.session_cookie.clear(),
    )
}

/// Changes the caller's password. Every other session ends; this one gets a new cookie.
pub async fn change_password(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
    Json(request): Json<ChangePasswordRequest>,
) -> Response {
    match state
        .auth_service
        .change_password(&user, &request.current_password, &request.new_password)
        .await
    {
        Ok(token) => with_cookie(
            StatusCode::NO_CONTENT.into_response(),
            state.session_cookie.set(&token),
        ),
        Err(error) => map_auth_error(&error),
    }
}

/// Marks the email of the link's user as verified. No session is needed: the link may be opened
/// on another device.
pub async fn verify_email(
    State(state): State<AppState>,
    Json(request): Json<VerifyEmailRequest>,
) -> Response {
    match state.auth_service.verify_email(&request.token).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => map_auth_error(&error),
    }
}

/// Emails the caller a new verification link.
pub async fn send_verification_email(
    State(state): State<AppState>,
    AuthUser(user): AuthUser,
) -> Response {
    match state.auth_service.send_verification_email(&user).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => map_auth_error(&error),
    }
}

/// Emails a reset link if an account has the address. The answer does not say whether one does.
pub async fn forgot_password(
    State(state): State<AppState>,
    Json(request): Json<ForgotPasswordRequest>,
) -> Response {
    match state
        .auth_service
        .request_password_reset(&request.email)
        .await
    {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(error) => map_auth_error(&error),
    }
}

/// Sets a new password with a reset link. Every session of the user ends, and no new one starts:
/// the user signs in with the new password.
pub async fn reset_password(
    State(state): State<AppState>,
    Json(request): Json<ResetPasswordRequest>,
) -> Response {
    match state
        .auth_service
        .reset_password(&request.token, &request.new_password)
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => map_auth_error(&error),
    }
}

/// The HTTP answer to each [`AuthError`].
pub fn map_auth_error(error: &AuthError) -> Response {
    let message = error.to_string();
    match error {
        AuthError::InvalidInput(_) | AuthError::InvalidLink => {
            error_response(StatusCode::BAD_REQUEST, &message)
        }
        AuthError::AlreadyExists | AuthError::EmailAlreadyVerified => {
            error_response(StatusCode::CONFLICT, &message)
        }
        AuthError::InvalidCredentials => error_response(StatusCode::UNAUTHORIZED, &message),
        AuthError::AccountBlocked | AuthError::WrongCurrentPassword => {
            error_response(StatusCode::FORBIDDEN, &message)
        }
        AuthError::TooManyAttempts { retry_after_secs } => with_retry_after(
            error_response(StatusCode::TOO_MANY_REQUESTS, &message),
            *retry_after_secs,
        ),
        AuthError::Busy => with_retry_after(
            error_response(StatusCode::SERVICE_UNAVAILABLE, &message),
            BUSY_RETRY_AFTER_SECS,
        ),
        AuthError::Internal(_) | AuthError::Repository(_) => {
            tracing::error!(error = %error, "auth request failed");
            error_response(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error")
        }
    }
}

fn with_cookie(mut response: Response, cookie: HeaderValue) -> Response {
    response.headers_mut().append(header::SET_COOKIE, cookie);
    response
}
