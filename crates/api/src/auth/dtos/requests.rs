use rewardio_core::{Password, SignUp};
use serde::Deserialize;

// `Password` hides itself in `Debug`, so these DTOs can derive it.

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
}
