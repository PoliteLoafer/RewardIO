use super::account::{Email, Login};
use super::error::HashError;
use crate::error::InvalidInput;
use async_trait::async_trait;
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

    /// Whether the password can match any stored hash. Sign-in answers other input without
    /// hashing.
    pub(super) fn is_plausible(&self) -> bool {
        (1..=PASSWORD_MAX_CHARS).contains(&self.char_count())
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

/// Counts the times a user has chosen a new password.
///
/// A session starts only if the version is still the one whose hash was checked, so a sign-in that
/// overlaps a password change cannot leave a session behind on the old password. Replacing the
/// hash of an unchanged password (a new cost or pepper) keeps the version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasswordVersion(pub i32);

/// A password that may be stored for an account: 15 to 128 characters, and not the account's login
/// or email.
///
/// There are no composition rules (digits, symbols): NIST SP 800-63B-4 advises against them.
#[derive(Clone, Debug)]
pub struct NewPassword(Password);

impl NewPassword {
    /// # Errors
    ///
    /// Returns a message for the user if the password breaks a rule.
    pub fn check(password: Password, login: &Login, email: &Email) -> Result<Self, InvalidInput> {
        if !(PASSWORD_MIN_CHARS..=PASSWORD_MAX_CHARS).contains(&password.char_count()) {
            return Err(InvalidInput::new(format!(
                "password must be {PASSWORD_MIN_CHARS} to {PASSWORD_MAX_CHARS} characters long"
            )));
        }

        let lowered = Zeroizing::new(password.expose().to_lowercase());
        if *lowered == login.as_str() || *lowered == email.as_str() {
            return Err(InvalidInput::new(
                "password must not be the same as the login or email",
            ));
        }
        Ok(Self(password))
    }

    #[must_use]
    pub fn as_password(&self) -> &Password {
        &self.0
    }
}

/// The result of checking a password against a stored hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verification {
    /// The password matches. `needs_rehash` is set when the hash uses an older algorithm,
    /// parameters or pepper, and should be replaced while the plain password is at hand.
    Valid {
        needs_rehash: bool,
    },
    Invalid,
}

/// Hashes and checks passwords. Implementations do the CPU-heavy work off the async runtime.
#[async_trait]
pub trait PasswordHasher: Send + Sync + fmt::Debug {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError>;

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError>;

    /// Does the same work as [`verify`](Self::verify) against a hash of no account, so a sign-in
    /// for an unknown login takes as long as one for a known login.
    async fn verify_dummy(&self, password: &Password) -> Result<(), HashError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password(text: &str) -> Password {
        Password::new(text.to_string())
    }

    fn check(text: &str) -> Result<NewPassword, InvalidInput> {
        NewPassword::check(
            password(text),
            &Login::parse("alice.long-login").unwrap(),
            &Email::parse("alice@example.com").unwrap(),
        )
    }

    #[test]
    fn debug_hides_password_and_hash() {
        let debug = format!(
            "{:?} {:?} {:?}",
            password("plain-text-password"),
            check("plain-text-password").unwrap(),
            PasswordHash::new("$argon2id$secret-hash".to_string())
        );

        assert!(!debug.contains("plain-text-password"), "leaked: {debug}");
        assert!(!debug.contains("secret-hash"), "leaked: {debug}");
    }

    #[test]
    fn password_length_is_counted_in_characters() {
        // 15 Cyrillic letters are 30 bytes in UTF-8, but 15 characters.
        check("пароль-пароль-п").unwrap();
        for invalid in ["fourteen-chars", &"x".repeat(129)] {
            assert_eq!(
                check(invalid).unwrap_err().to_string(),
                "password must be 15 to 128 characters long"
            );
        }
    }

    #[test]
    fn password_must_not_repeat_login_or_email() {
        for invalid in ["Alice.Long-Login", "ALICE@example.com"] {
            assert_eq!(
                check(invalid).unwrap_err().to_string(),
                "password must not be the same as the login or email"
            );
        }
    }

    #[test]
    fn plausible_passwords_are_non_empty_and_not_too_long() {
        assert!(password("short").is_plausible());
        assert!(!password("").is_plausible());
        assert!(!password(&"x".repeat(129)).is_plausible());
    }
}
