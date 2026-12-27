use crate::errors::AuthError;
use serde::{Deserialize, Deserializer};
use std::fmt;
use zeroize::Zeroizing;

/// Shortest password accepted for a new account or a password change. NIST SP 800-63B-4
/// (section 3.1.1.2) requires 15 characters when the password is the only factor.
pub const PASSWORD_MIN_CHARS: usize = 15;

/// Longest password accepted. NIST asks to allow at least 64; the cap bounds the hashing input.
pub const PASSWORD_MAX_CHARS: usize = 128;

/// A password as the user typed it.
///
/// The text is wiped from memory when the value is dropped, and `Debug` never shows it.
#[derive(Clone)]
pub struct Password(Zeroizing<String>);

impl Password {
    #[must_use]
    pub fn new(text: String) -> Self {
        Self(Zeroizing::new(text))
    }

    /// The plain text, for the password hasher only.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    fn char_count(&self) -> usize {
        self.0.chars().count()
    }
}

// Written by hand so the password never reaches logs or panic messages (M-PUBLIC-DEBUG).
impl fmt::Debug for Password {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Password(<redacted>)")
    }
}

// Request DTOs hold a `Password` directly, so the text never sits in a plain `String` field.
impl<'de> Deserialize<'de> for Password {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::new)
    }
}

/// A stored password hash: an Argon2id PHC string.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordHash(String);

impl PasswordHash {
    #[must_use]
    pub fn new(encoded: String) -> Self {
        Self(encoded)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// A leaked hash can be attacked offline, so it is never printed either.
impl fmt::Debug for PasswordHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PasswordHash(<redacted>)")
    }
}

/// Checks a new password: its length, and that it is not the login or the email.
///
/// There are no composition rules (digits, symbols): NIST SP 800-63B-4 advises against them.
///
/// # Errors
///
/// Returns [`AuthError::InvalidInput`] with a message for the user.
pub fn validate_new_password(
    password: &Password,
    login: &str,
    email: &str,
) -> Result<(), AuthError> {
    if !(PASSWORD_MIN_CHARS..=PASSWORD_MAX_CHARS).contains(&password.char_count()) {
        return Err(AuthError::InvalidInput(format!(
            "password must be {PASSWORD_MIN_CHARS} to {PASSWORD_MAX_CHARS} characters long"
        )));
    }

    let lowered = Zeroizing::new(password.expose().to_lowercase());
    if *lowered == login || *lowered == email {
        return Err(AuthError::InvalidInput(
            "password must not be the same as the login or email".to_string(),
        ));
    }

    Ok(())
}

/// Whether `password` can match any stored hash. Sign-in answers other input without hashing.
pub(crate) fn is_plausible_password(password: &Password) -> bool {
    (1..=PASSWORD_MAX_CHARS).contains(&password.char_count())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(text: &str) -> Password {
        Password::new(text.to_string())
    }

    #[test]
    fn debug_hides_password_and_hash() {
        let debug = format!(
            "{:?} {:?}",
            password("plain-text-password"),
            PasswordHash::new("$argon2id$secret-hash".to_string())
        );

        assert!(!debug.contains("plain-text-password"), "leaked: {debug}");
        assert!(!debug.contains("secret-hash"), "leaked: {debug}");
    }

    #[test]
    fn password_length_is_counted_in_characters() {
        // 15 Cyrillic letters are 30 bytes in UTF-8, but 15 characters.
        assert_eq!(
            validate_new_password(&password("пароль-пароль-п"), "alice", "a@example.com"),
            Ok(())
        );
        assert!(matches!(
            validate_new_password(&password("fourteen-chars"), "alice", "a@example.com"),
            Err(AuthError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_new_password(&password(&"x".repeat(129)), "alice", "a@example.com"),
            Err(AuthError::InvalidInput(_))
        ));
    }

    #[test]
    fn password_must_not_repeat_login_or_email() {
        let error = validate_new_password(
            &password("Alice.Long-Login"),
            "alice.long-login",
            "a@example.com",
        );
        assert_eq!(
            error,
            Err(AuthError::InvalidInput(
                "password must not be the same as the login or email".to_string()
            ))
        );
        assert!(
            validate_new_password(&password("alice@example.com"), "alice", "alice@example.com")
                .is_err()
        );
    }

    #[test]
    fn plausible_passwords_are_non_empty_and_not_too_long() {
        assert!(is_plausible_password(&password("short")));
        assert!(!is_plausible_password(&password("")));
        assert!(!is_plausible_password(&password(&"x".repeat(129))));
    }
}
