use super::password::{NewPassword, PasswordHash, PasswordVersion};
use crate::error::InvalidInput;

pub const LOGIN_MIN_CHARS: usize = 3;
pub const LOGIN_MAX_CHARS: usize = 32;
/// RFC 5321 (section 4.5.3.1.3) limits a path to 256 octets, angle brackets included.
pub const EMAIL_MAX_CHARS: usize = 254;
/// RFC 5321 (section 4.5.3.1.1).
const EMAIL_LOCAL_PART_MAX_CHARS: usize = 64;
/// RFC 1035 (section 2.3.4).
const DOMAIN_LABEL_MAX_CHARS: usize = 63;
pub const NAME_MAX_CHARS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UserId(pub i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// A login in its stored form: 3 to 32 of `a-z`, `0-9`, `.`, `_`, `-`, starting with a letter or
/// digit.
///
/// Logins are compared case-insensitively, so parsing trims and lower-cases them. The narrow
/// alphabet rules out look-alike Unicode logins.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Login(String);

impl Login {
    /// # Errors
    ///
    /// Returns a message for the user if the text cannot be a login.
    pub fn parse(text: &str) -> Result<Self, InvalidInput> {
        let login = text.trim().to_lowercase();
        let length_ok = (LOGIN_MIN_CHARS..=LOGIN_MAX_CHARS).contains(&login.chars().count());
        let alphabet_ok = login
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'));
        let start_ok = login.starts_with(|c: char| c.is_ascii_alphanumeric());

        if length_ok && alphabet_ok && start_ok {
            Ok(Self(login))
        } else {
            Err(InvalidInput::new(format!(
                "login must be {LOGIN_MIN_CHARS} to {LOGIN_MAX_CHARS} characters of a-z, 0-9, \
                 '.', '_' or '-', starting with a letter or digit"
            )))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An email address in its stored form: a plain `local@domain.tld`.
///
/// Addresses are compared case-insensitively, so parsing trims and lower-cases them. Only the
/// plain ASCII form is accepted: no display name (`x<a@b.example>`), quotes or comments. A mail
/// library reads those as another address, which would let one mailbox hide behind many accounts.
/// Whether the address exists can only be proven by sending mail.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Email(String);

impl Email {
    /// # Errors
    ///
    /// Returns a message for the user if the text is not a plain address.
    pub fn parse(text: &str) -> Result<Self, InvalidInput> {
        let email = text.trim().to_lowercase();
        let valid = email.len() <= EMAIL_MAX_CHARS
            && email
                .split_once('@')
                .is_some_and(|(local, domain)| is_local_part(local) && is_domain(domain));

        if valid {
            Ok(Self(email))
        } else {
            Err(InvalidInput::new("email address is not valid"))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The `dot-atom` of RFC 5322 (section 3.2.3): words of `atext` separated by single dots.
fn is_local_part(text: &str) -> bool {
    let is_atext = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~".contains(c);
    text.len() <= EMAIL_LOCAL_PART_MAX_CHARS
        && text
            .split('.')
            .all(|word| !word.is_empty() && word.chars().all(is_atext))
}

/// A host name of two labels or more. An internationalized domain is written in its ASCII form
/// (`xn--…`).
fn is_domain(text: &str) -> bool {
    let is_label = |label: &str| {
        (1..=DOMAIN_LABEL_MAX_CHARS).contains(&label.len())
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    };
    text.contains('.') && text.split('.').all(is_label)
}

/// The name shown to people: 1 to 100 characters after trimming, no control characters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayName(String);

impl DisplayName {
    /// # Errors
    ///
    /// Returns a message for the user if the name is empty, too long or has control characters.
    pub fn parse(text: &str) -> Result<Self, InvalidInput> {
        let name = text.trim();
        let length_ok = (1..=NAME_MAX_CHARS).contains(&name.chars().count());

        if length_ok && !name.chars().any(char::is_control) {
            Ok(Self(name.to_string()))
        } else {
            Err(InvalidInput::new(format!(
                "name must be 1 to {NAME_MAX_CHARS} characters, without control characters"
            )))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A user as the rest of the application sees it: without the password hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub login: Login,
    pub name: DisplayName,
    pub email: Email,
    /// Whether the user followed a link sent to `email`.
    pub email_verified: bool,
    pub role: UserRole,
    pub status: UserStatus,
}

/// A user with the password hash, for the code that checks or changes the password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub user: User,
    pub password_hash: PasswordHash,
    pub password_version: PasswordVersion,
}

/// What a visitor submits to create an account, already checked.
#[derive(Clone, Debug)]
pub struct SignUp {
    pub login: Login,
    pub email: Email,
    pub name: DisplayName,
    pub password: NewPassword,
}

/// An account to store: active, with the email not yet verified.
#[derive(Clone, Debug)]
pub struct NewAccount {
    pub login: Login,
    pub name: DisplayName,
    pub email: Email,
    pub role: UserRole,
    pub password_hash: PasswordHash,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins_and_emails_are_trimmed_and_lowercased() {
        assert_eq!(
            Login::parse("  Alice.Smith ").unwrap().as_str(),
            "alice.smith"
        );
        assert_eq!(
            Email::parse(" Alice@Example.COM").unwrap().as_str(),
            "alice@example.com"
        );
    }

    #[test]
    fn login_rules() {
        for valid in ["bob", "alice.smith", "a_b-c", "42nd", &"a".repeat(32)] {
            assert!(Login::parse(valid).is_ok(), "{valid}");
        }
        for invalid in [
            "",
            "ab",
            &"a".repeat(33),
            ".alice",
            "-alice",
            "alice smith",
            "alice@home",
            "аlice", // Cyrillic "а"
        ] {
            assert!(Login::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn plain_addresses_are_emails() {
        for valid in [
            "a@example.com",
            "first.last+tag@mail.example.co.uk",
            "o'brien@example.com",
            "a@xn--e1afmkfd.example",
            &format!("{}@example.com", "a".repeat(64)),
        ] {
            assert!(Email::parse(valid).is_ok(), "{valid}");
        }
    }

    #[test]
    fn anything_a_mail_library_could_read_differently_is_not_an_email() {
        let too_long = format!("a@{}.com", "b".repeat(63).repeat(4));
        for invalid in [
            "",
            "alice",
            "@example.com",
            "alice@",
            "alice@example",
            "alice@.example.com",
            "alice@example.com.",
            "alice@example..com",
            "alice@-example.com",
            "a@b@example.com",
            "alice smith@example.com",
            "alice@example.com\nBcc: eve@example.com",
            "x<victim@example.com>",
            "\"x\"@example.com",
            "victim(comment)@example.com",
            "a,b@example.com",
            "a..b@example.com",
            ".a@example.com",
            "a@[127.0.0.1]",
            "алiса@example.com",
            &format!("{}@example.com", "a".repeat(65)),
            too_long.as_str(),
        ] {
            assert!(Email::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn name_rules() {
        assert_eq!(
            DisplayName::parse(" Олена Smith ").unwrap().as_str(),
            "Олена Smith"
        );
        DisplayName::parse(&"a".repeat(100)).unwrap();
        for invalid in ["", "   ", "a\nb", &"a".repeat(101)] {
            assert!(DisplayName::parse(invalid).is_err(), "{invalid:?}");
        }
    }
}
