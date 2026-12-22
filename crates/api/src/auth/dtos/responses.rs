use rewardio_core::{User, UserRole};
use serde::Serialize;

/// What the API shows of a user: never the id, the status or anything about the password.
#[derive(Serialize, Debug)]
pub struct UserResponse {
    pub login: String,
    pub name: String,
    pub email: String,
    pub email_verified: bool,
    pub role: UserRole,
}

impl From<User> for UserResponse {
    fn from(user: User) -> Self {
        Self {
            login: user.login,
            name: user.name,
            email: user.email,
            email_verified: user.email_verified,
            role: user.role,
        }
    }
}
