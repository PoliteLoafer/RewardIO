//! The JSON bodies of the auth endpoints.

use rewardio_core::InvalidInput;
use rewardio_core::auth::{
    DisplayName, Email, Login, NewPassword, Password, SignUp, User, UserRole,
};
use serde::{Deserialize, Serialize};
use std::fmt;

// `Password` hides itself in `Debug`, so the DTOs with only passwords can derive it. Those with a
// link token write `Debug` by hand: the token is a bearer secret.

#[derive(Deserialize, Debug)]
pub(super) struct SignupRequest {
    pub(super) login: String,
    pub(super) password: Password,
    pub(super) name: String,
    pub(super) email: String,
}

impl TryFrom<SignupRequest> for SignUp {
    type Error = InvalidInput;

    fn try_from(request: SignupRequest) -> Result<Self, InvalidInput> {
        let login = Login::parse(&request.login)?;
        let email = Email::parse(&request.email)?;
        let name = DisplayName::parse(&request.name)?;
        let password = NewPassword::check(request.password, &login, &email)?;
        Ok(Self {
            login,
            email,
            name,
            password,
        })
    }
}

#[derive(Deserialize, Debug)]
pub(super) struct SigninRequest {
    pub(super) login: String,
    pub(super) password: Password,
}

#[derive(Deserialize, Debug)]
pub(super) struct ChangePasswordRequest {
    pub(super) current_password: Password,
    pub(super) new_password: Password,
}

/// The token from a verification link.
#[derive(Deserialize)]
pub(super) struct VerifyEmailRequest {
    pub(super) token: String,
}

impl fmt::Debug for VerifyEmailRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifyEmailRequest")
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Deserialize, Debug)]
pub(super) struct ForgotPasswordRequest {
    pub(super) email: String,
}

/// The token from a reset link, and the new password.
#[derive(Deserialize)]
pub(super) struct ResetPasswordRequest {
    pub(super) token: String,
    pub(super) new_password: Password,
}

impl fmt::Debug for ResetPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetPasswordRequest")
            .field("token", &"<redacted>")
            .field("new_password", &self.new_password)
            .finish()
    }
}

/// What the API shows of a user: never the id, the status or anything about the password.
#[derive(Serialize, Debug)]
pub(super) struct UserResponse {
    pub(super) login: String,
    pub(super) name: String,
    pub(super) email: String,
    pub(super) email_verified: bool,
    pub(super) role: &'static str,
}

impl From<User> for UserResponse {
    fn from(user: User) -> Self {
        Self {
            login: user.login.as_str().to_string(),
            name: user.name.as_str().to_string(),
            email: user.email.as_str().to_string(),
            email_verified: user.email_verified,
            role: match user.role {
                UserRole::Admin => "Admin",
                UserRole::User => "User",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_passwords() {
        let signup: SignupRequest = serde_json::from_value(serde_json::json!({
            "login": "alice",
            "password": "plain-text-password",
            "name": "Alice",
            "email": "alice@example.com",
        }))
        .unwrap();
        let change: ChangePasswordRequest = serde_json::from_value(serde_json::json!({
            "current_password": "plain-text-password",
            "new_password": "plain-text-password",
        }))
        .unwrap();

        for debug in [format!("{signup:?}"), format!("{change:?}")] {
            assert!(
                !debug.contains("plain-text-password"),
                "password leaked: {debug}"
            );
        }
        assert_eq!(signup.password.expose(), "plain-text-password");
    }

    #[test]
    fn debug_hides_link_tokens() {
        let verify: VerifyEmailRequest =
            serde_json::from_value(serde_json::json!({ "token": "link-token-value" })).unwrap();
        let reset: ResetPasswordRequest = serde_json::from_value(serde_json::json!({
            "token": "link-token-value",
            "new_password": "plain-text-password",
        }))
        .unwrap();

        for debug in [format!("{verify:?}"), format!("{reset:?}")] {
            assert!(!debug.contains("link-token-value"), "token leaked: {debug}");
            assert!(
                !debug.contains("plain-text-password"),
                "password leaked: {debug}"
            );
        }
    }
}
