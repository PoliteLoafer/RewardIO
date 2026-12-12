use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum UserRole {
    Admin,
    User,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct User {
    pub login: String,
    pub password: String,
    pub name: String,
    pub email: String,
    pub role: UserRole,
}

// Written by hand so the password (hash) never reaches logs or panic messages (M-PUBLIC-DEBUG).
impl fmt::Debug for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("User")
            .field("login", &self.login)
            .field("password", &"<redacted>")
            .field("name", &self.name)
            .field("email", &self.email)
            .field("role", &self.role)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_password() {
        let user = User {
            login: "alice".to_string(),
            password: "$2b$12$secret-hash".to_string(),
            name: "Alice".to_string(),
            email: "alice@example.com".to_string(),
            role: UserRole::User,
        };

        let debug = format!("{user:?}");

        assert!(!debug.contains("secret-hash"), "password leaked: {debug}");
        assert!(debug.contains("alice"));
    }
}
