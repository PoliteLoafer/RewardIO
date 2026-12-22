use crate::domain::password::{Password, PasswordHash};
use crate::errors::AuthError;
use serde::Serialize;

pub const LOGIN_MIN_CHARS: usize = 3;
pub const LOGIN_MAX_CHARS: usize = 32;
/// RFC 5321 (section 4.5.3.1.3) limits a path to 256 octets, angle brackets included.
pub const EMAIL_MAX_CHARS: usize = 254;
pub const NAME_MAX_CHARS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UserId(pub i32);

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserRole {
    Admin,
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserStatus {
    Active,
    /// Cannot sign in, and existing sessions stop working.
    Blocked,
}

/// A user as the rest of the application sees it: without the password hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub login: String,
    pub name: String,
    pub email: String,
    /// Whether the user followed a link sent to `email`.
    pub email_verified: bool,
    pub role: UserRole,
    pub status: UserStatus,
}

/// A user with the password hash, for the code that checks or changes the password.
#[derive(Clone, Debug)]
pub struct Account {
    pub user: User,
    pub password_hash: PasswordHash,
}

/// A user to store, active and with the email not yet verified. The login and email are
/// already normalized and validated.
#[derive(Clone, Debug)]
pub struct NewUser {
    pub login: String,
    pub name: String,
    pub email: String,
    pub role: UserRole,
    pub password_hash: PasswordHash,
}

/// What a visitor submits to create an account, before any check.
#[derive(Clone, Debug)]
pub struct SignUp {
    pub login: String,
    pub password: Password,
    pub name: String,
    pub email: String,
}

/// Logins are compared case-insensitively, so they are stored trimmed and in lower case.
#[must_use]
pub fn normalize_login(login: &str) -> String {
    login.trim().to_lowercase()
}

/// Emails are compared case-insensitively, so they are stored trimmed and in lower case.
#[must_use]
pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Checks a normalized login: 3 to 32 of `a-z`, `0-9`, `.`, `_`, `-`, starting with a letter or
/// digit. The narrow alphabet rules out look-alike Unicode logins.
///
/// # Errors
///
/// Returns [`AuthError::InvalidInput`] with a message for the user.
pub fn validate_login(login: &str) -> Result<(), AuthError> {
    let length_ok = (LOGIN_MIN_CHARS..=LOGIN_MAX_CHARS).contains(&login.chars().count());
    let alphabet_ok = login
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
    let start_ok = login
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric());

    if length_ok && alphabet_ok && start_ok {
        Ok(())
    } else {
        Err(AuthError::InvalidInput(format!(
            "login must be {LOGIN_MIN_CHARS} to {LOGIN_MAX_CHARS} characters of a-z, 0-9, '.', '_' \
             or '-', starting with a letter or digit"
        )))
    }
}

/// Checks the shape of a normalized email. Whether it exists can only be proven by sending mail.
///
/// # Errors
///
/// Returns [`AuthError::InvalidInput`] with a message for the user.
pub fn validate_email(email: &str) -> Result<(), AuthError> {
    let shape_ok = match email.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        }
        None => false,
    };
    let characters_ok = !email.chars().any(|c| c.is_whitespace() || c.is_control());

    if shape_ok && characters_ok && email.chars().count() <= EMAIL_MAX_CHARS {
        Ok(())
    } else {
        Err(AuthError::InvalidInput(
            "email address is not valid".to_string(),
        ))
    }
}

/// Checks a trimmed display name: 1 to 100 characters, no control characters.
///
/// # Errors
///
/// Returns [`AuthError::InvalidInput`] with a message for the user.
pub fn validate_name(name: &str) -> Result<(), AuthError> {
    let length_ok = (1..=NAME_MAX_CHARS).contains(&name.chars().count());

    if length_ok && !name.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(AuthError::InvalidInput(format!(
            "name must be 1 to {NAME_MAX_CHARS} characters, without control characters"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins_and_emails_are_trimmed_and_lowercased() {
        assert_eq!(normalize_login("  Alice.Smith "), "alice.smith");
        assert_eq!(normalize_email(" Alice@Example.COM"), "alice@example.com");
    }

    #[test]
    fn login_rules() {
        for valid in ["bob", "alice.smith", "a_1-2", "007"] {
            assert_eq!(validate_login(valid), Ok(()), "{valid}");
        }
        for invalid in [
            "ab",
            ".alice",
            "alice smith",
            "аліса",
            "a@b",
            &"x".repeat(33),
            "",
        ] {
            assert!(
                matches!(validate_login(invalid), Err(AuthError::InvalidInput(_))),
                "{invalid}"
            );
        }
    }

    #[test]
    fn email_rules() {
        assert_eq!(validate_email("alice@example.com"), Ok(()));
        for invalid in [
            "alice",
            "@example.com",
            "alice@example",
            "alice@.example.com",
            "alice@example.com.",
            "a@b@example.com",
            "alice @example.com",
        ] {
            assert_eq!(
                validate_email(invalid),
                Err(AuthError::InvalidInput(
                    "email address is not valid".to_string()
                )),
                "{invalid}"
            );
        }
    }

    #[test]
    fn name_rules() {
        assert_eq!(validate_name("Аліса Сміт"), Ok(()));
        assert!(validate_name("").is_err());
        assert!(validate_name("line\nbreak").is_err());
        assert!(validate_name(&"x".repeat(101)).is_err());
    }
}
