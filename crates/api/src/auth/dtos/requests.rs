use rewardio_core::{User, UserRole};
use serde::Deserialize;
use std::fmt;

#[derive(Deserialize)]
pub struct SignupRequest {
    pub login: String,
    pub password: String,
    pub name: String,
    pub email: String,
}

impl SignupRequest {
    #[must_use]
    pub fn into_user(self) -> User {
        User {
            login: self.login,
            password: self.password,
            name: self.name,
            email: self.email,
            role: UserRole::User,
        }
    }
}

// The request DTOs carry the plain-text password, so `Debug` is written by hand (M-PUBLIC-DEBUG).
impl fmt::Debug for SignupRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignupRequest")
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .field("name", &self.name)
            .field("email", &self.email)
            .finish()
    }
}

#[derive(Deserialize)]
pub struct SigninRequest {
    pub login: String,
    pub password: String,
}

impl fmt::Debug for SigninRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigninRequest")
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_passwords() {
        let signup = SignupRequest {
            login: "alice".to_string(),
            password: "plain-text-password".to_string(),
            name: "Alice".to_string(),
            email: "alice@example.com".to_string(),
        };
        let signin = SigninRequest {
            login: "alice".to_string(),
            password: "plain-text-password".to_string(),
        };

        for debug in [format!("{signup:?}"), format!("{signin:?}")] {
            assert!(
                !debug.contains("plain-text-password"),
                "password leaked: {debug}"
            );
            assert!(debug.contains("alice"));
        }
    }
}
