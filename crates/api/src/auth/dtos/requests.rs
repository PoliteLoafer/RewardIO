use rewardio_core::{Password, SignUp};
use serde::Deserialize;
use std::fmt;

// `Password` hides itself in `Debug`, so the DTOs with only passwords can derive it. Those with a
// link token write `Debug` by hand: the token is a bearer secret.

#[derive(Deserialize, Debug)]
pub struct SignupRequest {
    pub login: String,
    pub password: Password,
    pub name: String,
    pub email: String,
}

impl From<SignupRequest> for SignUp {
    fn from(request: SignupRequest) -> Self {
        Self {
            login: request.login,
            password: request.password,
            name: request.name,
            email: request.email,
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct SigninRequest {
    pub login: String,
    pub password: Password,
}

#[derive(Deserialize, Debug)]
pub struct ChangePasswordRequest {
    pub current_password: Password,
    pub new_password: Password,
}

/// The token from a verification link.
#[derive(Deserialize)]
pub struct VerifyEmailRequest {
    pub token: String,
}

impl fmt::Debug for VerifyEmailRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifyEmailRequest")
            .field("token", &"<redacted>")
            .finish()
    }
}

#[derive(Deserialize, Debug)]
pub struct ForgotPasswordRequest {
    pub email: String,
}

/// The token from a reset link, and the new password.
#[derive(Deserialize)]
pub struct ResetPasswordRequest {
    pub token: String,
    pub new_password: Password,
}

impl fmt::Debug for ResetPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetPasswordRequest")
            .field("token", &"<redacted>")
            .field("new_password", &self.new_password)
            .finish()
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
