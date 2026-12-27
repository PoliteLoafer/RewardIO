//! Accounts, sign-in, sessions, email verification and password reset.

mod account;
mod email;
mod error;
mod lockout;
mod password;
mod service;
mod session;
mod store;
mod token;

pub use account::{
    Account, DisplayName, EMAIL_MAX_CHARS, Email, LOGIN_MAX_CHARS, LOGIN_MIN_CHARS, Login,
    NAME_MAX_CHARS, NewAccount, SignUp, User, UserId, UserRole, UserStatus,
};
pub use email::{
    Delivery, DeliveryPolicy, DueEmail, EMAIL_RETENTION, EmailId, EmailLimits, LinkPurpose,
    MailError, Mailer,
};
pub use error::{AuthError, HashError};
pub use lockout::{Admission, LockoutPolicy, LoginAttempts};
pub use password::{
    NewPassword, PASSWORD_MAX_CHARS, PASSWORD_MIN_CHARS, Password, PasswordHash, PasswordHasher,
    PasswordVersion, Verification,
};
pub use service::{AuthAdapters, AuthPolicies, AuthService, SignedIn};
pub use session::{Session, SessionPolicy};
pub use store::{
    AccountStore, AuthStore, EmailStore, LoginAttemptStore, PasswordChange, SessionStore,
};
pub use token::{SecretToken, TokenHash};
