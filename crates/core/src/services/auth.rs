use crate::domain::email_link::{EMAIL_LINK_WINDOW, EmailLink, EmailLinkPolicy, LinkPurpose};
use crate::domain::login_attempts::{Admission, LockoutPolicy};
use crate::domain::password::{Password, is_plausible_password, validate_new_password};
use crate::domain::session::SessionPolicy;
use crate::domain::token::SecretToken;
use crate::domain::user::{
    Account, NewUser, SignUp, User, UserId, UserRole, UserStatus, normalize_email, normalize_login,
    validate_email, validate_login, validate_name,
};
use crate::errors::{AuthError, RepositoryError};
use crate::repositories::email_link::EmailLinkRepository;
use crate::repositories::login_attempts::LoginAttemptRepository;
use crate::repositories::session::SessionRepository;
use crate::repositories::user::UserRepository;
use crate::services::clock::Clock;
use crate::services::mailer::Mailer;
use crate::services::password_hasher::{PasswordHasher, Verification};
use async_trait::async_trait;
use std::fmt;
use std::sync::Arc;
use time::{Duration, OffsetDateTime};

/// Failed attempts of a login are forgotten after a day without new ones.
const FORGET_ATTEMPTS_AFTER: Duration = Duration::days(1);

/// Audit events go to their own tracing target, so they can be routed and kept apart.
const AUDIT: &str = "audit";

/// A successful sign-in: the user and the token for the session cookie.
#[derive(Debug)]
pub struct SignedIn {
    pub user: User,
    pub token: SecretToken,
}

#[async_trait]
pub trait AuthService: Send + Sync + fmt::Debug {
    /// Creates an account and emails a link to verify the address. It does not sign the user
    /// in. An email that cannot be sent does not fail the sign-up.
    async fn sign_up(&self, request: SignUp) -> Result<User, AuthError>;

    /// Checks the credentials and starts a session.
    async fn sign_in(&self, login: &str, password: &Password) -> Result<SignedIn, AuthError>;

    /// Returns the user of a live session, or `None` for a missing, expired or revoked one.
    async fn authenticate(&self, token: &str) -> Result<Option<User>, AuthError>;

    /// Ends one session. An unknown token is not an error.
    async fn sign_out(&self, token: &str) -> Result<(), AuthError>;

    /// Ends every session of the user.
    async fn sign_out_everywhere(&self, user_id: UserId) -> Result<(), AuthError>;

    /// Changes the password, ends every session of the user and starts a new one.
    async fn change_password(
        &self,
        user: &User,
        current: &Password,
        new: &Password,
    ) -> Result<SecretToken, AuthError>;

    /// Emails the user a new link to verify their address.
    async fn send_verification_email(&self, user: &User) -> Result<(), AuthError>;

    /// Marks the address of the link's user as verified. The link works once.
    async fn verify_email(&self, token: &str) -> Result<(), AuthError>;

    /// Emails a password reset link if an active account has this address. Whether one does is
    /// never told: only a malformed address is an error.
    async fn request_password_reset(&self, email: &str) -> Result<(), AuthError>;

    /// Sets a new password with a reset link and ends every session of the user. It does not
    /// sign the user in. The link works once.
    async fn reset_password(&self, token: &str, new: &Password) -> Result<(), AuthError>;

    /// Deletes expired sessions and email links, and forgotten sign-in attempts.
    async fn purge_expired(&self) -> Result<(), AuthError>;
}

#[derive(Debug)]
pub struct AuthServiceImpl {
    pub users: Arc<dyn UserRepository>,
    pub sessions: Arc<dyn SessionRepository>,
    pub login_attempts: Arc<dyn LoginAttemptRepository>,
    pub email_links: Arc<dyn EmailLinkRepository>,
    pub hasher: Arc<dyn PasswordHasher>,
    pub mailer: Arc<dyn Mailer>,
    pub clock: Arc<dyn Clock>,
    pub session_policy: SessionPolicy,
    pub lockout_policy: LockoutPolicy,
    pub email_link_policy: EmailLinkPolicy,
}

#[async_trait]
impl AuthService for AuthServiceImpl {
    async fn sign_up(&self, request: SignUp) -> Result<User, AuthError> {
        let login = normalize_login(&request.login);
        let email = normalize_email(&request.email);
        let name = request.name.trim().to_string();
        validate_login(&login)?;
        validate_email(&email)?;
        validate_name(&name)?;
        validate_new_password(&request.password, &login, &email)?;

        // Hashing comes before the uniqueness check (done by the database on insert), so a taken
        // login does not answer faster than a free one.
        let password_hash = self.hasher.hash(&request.password).await?;
        // Sign-up only ever creates plain users; admins are made by hand in the database.
        let new_user = NewUser {
            login,
            name,
            email,
            role: UserRole::User,
            password_hash,
        };

        let user = match self.users.create(new_user).await {
            Ok(user) => user,
            Err(RepositoryError::Conflict(_)) => return Err(AuthError::AlreadyExists),
            Err(error) => return Err(error.into()),
        };
        tracing::info!(target: AUDIT, user_id = user.id.0, "account created");

        // The account exists either way, and the user can ask for another link.
        if let Err(error) = self.send_link(&user, LinkPurpose::VerifyEmail).await {
            tracing::warn!(user_id = user.id.0, error = %error, "could not send the verification email");
        }
        Ok(user)
    }

    async fn sign_in(&self, login: &str, password: &Password) -> Result<SignedIn, AuthError> {
        let login = normalize_login(login);
        // No account has a login that sign-up refuses, so such input needs no lookup.
        if validate_login(&login).is_err() || !is_plausible_password(password) {
            return Err(AuthError::InvalidCredentials);
        }
        self.admit_attempt(&login).await?;

        // The typed login is not logged: people sometimes type their password into that field.
        let Some(account) = self.users.find_account_by_login(&login).await? else {
            self.hasher.verify_dummy(password).await?;
            tracing::info!(target: AUDIT, "sign-in failed: unknown login");
            return Err(AuthError::InvalidCredentials);
        };
        let user_id = account.user.id.0;

        let Verification::Valid { needs_rehash } =
            self.hasher.verify(password, &account.password_hash).await?
        else {
            tracing::info!(target: AUDIT, user_id, "sign-in failed: wrong password");
            return Err(AuthError::InvalidCredentials);
        };
        self.login_attempts.reset(&login).await?;

        // Checked only after the password, so the status is not revealed to someone guessing.
        if account.user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "sign-in refused: account blocked");
            return Err(AuthError::AccountBlocked);
        }
        if needs_rehash {
            self.upgrade_hash(&account, password).await;
        }

        let token = self.start_session(account.user.id).await?;
        tracing::info!(target: AUDIT, user_id, "signed in");
        Ok(SignedIn {
            user: account.user,
            token,
        })
    }

    async fn authenticate(&self, token: &str) -> Result<Option<User>, AuthError> {
        let Some(token) = SecretToken::parse(token) else {
            return Ok(None);
        };
        let token_hash = token.hash();
        let Some(session) = self.sessions.find(&token_hash).await? else {
            return Ok(None);
        };

        let now = self.clock.now();
        if !self.session_policy.is_live(&session, now) {
            self.sessions.delete(&token_hash).await?;
            return Ok(None);
        }

        // Read on every request, so a blocked user or a changed role takes effect at once.
        let user = self.users.find_by_id(session.user_id).await?;
        let Some(user) = user.filter(|user| user.status == UserStatus::Active) else {
            self.sessions.delete(&token_hash).await?;
            return Ok(None);
        };

        if session.needs_touch(now) {
            self.sessions.touch(&token_hash, now).await?;
        }
        Ok(Some(user))
    }

    async fn sign_out(&self, token: &str) -> Result<(), AuthError> {
        if let Some(token) = SecretToken::parse(token) {
            self.sessions.delete(&token.hash()).await?;
        }
        Ok(())
    }

    async fn sign_out_everywhere(&self, user_id: UserId) -> Result<(), AuthError> {
        self.sessions.delete_for_user(user_id).await?;
        tracing::info!(target: AUDIT, user_id = user_id.0, "signed out everywhere");
        Ok(())
    }

    async fn change_password(
        &self,
        user: &User,
        current: &Password,
        new: &Password,
    ) -> Result<SecretToken, AuthError> {
        validate_new_password(new, &user.login, &user.email)?;
        // A stolen session must not become a way to guess the password without limits.
        self.admit_attempt(&user.login).await?;

        let account = self
            .users
            .find_account_by_id(user.id)
            .await?
            .ok_or(AuthError::InvalidCredentials)?;
        if self.hasher.verify(current, &account.password_hash).await? == Verification::Invalid {
            tracing::info!(target: AUDIT, user_id = user.id.0, "password change refused: wrong password");
            return Err(AuthError::WrongCurrentPassword);
        }
        self.login_attempts.reset(&user.login).await?;

        let new_hash = self.hasher.hash(new).await?;
        // Sessions go first: if a later step fails, the user is signed out everywhere with the
        // old password still valid, never left with other sessions on a new password.
        self.sessions.delete_for_user(user.id).await?;
        let replaced = self
            .users
            .replace_password_hash(user.id, &account.password_hash, &new_hash)
            .await?;
        if !replaced {
            // Another change won the race; this one's "current password" is no longer current.
            return Err(AuthError::WrongCurrentPassword);
        }
        // A reset link sent before the change must not be able to undo it.
        self.email_links
            .delete_for_user(user.id, LinkPurpose::ResetPassword)
            .await?;

        let token = self.start_session(user.id).await?;
        tracing::info!(target: AUDIT, user_id = user.id.0, "password changed");
        Ok(token)
    }

    async fn send_verification_email(&self, user: &User) -> Result<(), AuthError> {
        if user.email_verified {
            return Err(AuthError::EmailAlreadyVerified);
        }
        self.send_link(user, LinkPurpose::VerifyEmail).await
    }

    async fn verify_email(&self, token: &str) -> Result<(), AuthError> {
        let token = SecretToken::parse(token).ok_or(AuthError::InvalidLink)?;
        let now = self.clock.now();
        let link = self
            .email_links
            .take(&token.hash(), LinkPurpose::VerifyEmail)
            .await?
            .filter(|link| link.is_live(now))
            .ok_or(AuthError::InvalidLink)?;

        if !self
            .users
            .mark_email_verified(link.user_id, &link.email, now)
            .await?
        {
            // The user is gone or has another address now.
            return Err(AuthError::InvalidLink);
        }
        // The other links sent to the address have nothing left to prove.
        self.email_links
            .delete_for_user(link.user_id, LinkPurpose::VerifyEmail)
            .await?;
        tracing::info!(target: AUDIT, user_id = link.user_id.0, "email verified");
        Ok(())
    }

    async fn request_password_reset(&self, email: &str) -> Result<(), AuthError> {
        let email = normalize_email(email);
        validate_email(&email)?;

        // From here on, the answer is the same whether or not an account has the address.
        let Some(user) = self.users.find_by_email(&email).await? else {
            tracing::info!(target: AUDIT, "password reset requested for an unknown email");
            return Ok(());
        };
        let user_id = user.id.0;
        if user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "password reset refused: account blocked");
            return Ok(());
        }

        match self.send_link(&user, LinkPurpose::ResetPassword).await {
            Ok(()) => {}
            Err(AuthError::TooManyAttempts { .. }) => {
                tracing::info!(target: AUDIT, user_id, "password reset email not sent: sent too often");
            }
            Err(error) => {
                tracing::warn!(user_id, error = %error, "could not send the password reset email");
            }
        }
        Ok(())
    }

    async fn reset_password(&self, token: &str, new: &Password) -> Result<(), AuthError> {
        let token_hash = SecretToken::parse(token)
            .ok_or(AuthError::InvalidLink)?
            .hash();
        let now = self.clock.now();

        // The link is checked before the costly hash and used up only after it, so a request
        // that fails on the way (a weak password, a busy hasher) leaves it working.
        let link = self
            .email_links
            .find(&token_hash, LinkPurpose::ResetPassword)
            .await?
            .filter(|link| link.is_live(now))
            .ok_or(AuthError::InvalidLink)?;
        let user = self
            .users
            .find_by_id(link.user_id)
            .await?
            .filter(|user| user.email == link.email)
            .ok_or(AuthError::InvalidLink)?;
        let user_id = user.id.0;
        if user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "password reset refused: account blocked");
            return Err(AuthError::AccountBlocked);
        }
        validate_new_password(new, &user.login, &user.email)?;
        let new_hash = self.hasher.hash(new).await?;

        if self
            .email_links
            .take(&token_hash, LinkPurpose::ResetPassword)
            .await?
            .is_none()
        {
            // A concurrent request with the same link got there first.
            return Err(AuthError::InvalidLink);
        }
        // Sessions go first, as in a password change: whoever knew the old password is out
        // even if a later step fails.
        self.sessions.delete_for_user(user.id).await?;
        self.users.set_password_hash(user.id, &new_hash).await?;
        self.email_links
            .delete_for_user(user.id, LinkPurpose::ResetPassword)
            .await?;
        // The link reached the mailbox, which is all a verification link proves.
        self.users
            .mark_email_verified(user.id, &user.email, now)
            .await?;
        // The owner has proven who they are; a lockout left by someone guessing must not keep
        // them out.
        self.login_attempts.reset(&user.login).await?;

        tracing::info!(target: AUDIT, user_id, "password reset");
        Ok(())
    }

    async fn purge_expired(&self) -> Result<(), AuthError> {
        let now = self.clock.now();
        let sessions = self
            .sessions
            .delete_expired(now, now - self.session_policy.idle_timeout())
            .await?;
        let login_attempts = self
            .login_attempts
            .delete_stale(now - FORGET_ATTEMPTS_AFTER)
            .await?;
        // Kept for a day, past their expiry, because the daily email limit counts them.
        let email_links = self
            .email_links
            .delete_created_before(now - EMAIL_LINK_WINDOW)
            .await?;
        tracing::info!(
            sessions,
            login_attempts,
            email_links,
            "purged expired auth records"
        );
        Ok(())
    }
}

impl AuthServiceImpl {
    async fn admit_attempt(&self, login_key: &str) -> Result<(), AuthError> {
        let now = self.clock.now();
        match self
            .login_attempts
            .admit(login_key, now, &self.lockout_policy)
            .await?
        {
            Admission::Allowed => Ok(()),
            Admission::Locked { until } => {
                tracing::info!(target: AUDIT, "sign-in attempt refused: login locked");
                Err(AuthError::TooManyAttempts {
                    retry_after_secs: seconds_until(now, until),
                })
            }
        }
    }

    async fn start_session(&self, user_id: UserId) -> Result<SecretToken, AuthError> {
        let token = SecretToken::generate()
            .map_err(|error| AuthError::Internal(format!("no random session token: {error}")))?;
        let session = self
            .session_policy
            .start(token.hash(), user_id, self.clock.now());
        self.sessions.create(&session).await?;
        Ok(token)
    }

    /// Stores a new link for the user and emails it, unless too many went out lately.
    async fn send_link(&self, user: &User, purpose: LinkPurpose) -> Result<(), AuthError> {
        let token = SecretToken::generate()
            .map_err(|error| AuthError::Internal(format!("no random link token: {error}")))?;
        let now = self.clock.now();
        let link = EmailLink {
            token_hash: token.hash(),
            user_id: user.id,
            purpose,
            email: user.email.clone(),
            created_at: now,
            expires_at: now + purpose.lifetime(),
        };

        if let Admission::Locked { until } = self
            .email_links
            .issue(&link, &self.email_link_policy)
            .await?
        {
            return Err(AuthError::TooManyAttempts {
                retry_after_secs: seconds_until(now, until),
            });
        }
        self.mailer.send_link(&user.email, purpose, &token).await?;
        tracing::info!(target: AUDIT, user_id = user.id.0, ?purpose, "email link sent");
        Ok(())
    }

    /// Replaces an outdated hash. Failing here must not fail the sign-in, so errors are logged.
    async fn upgrade_hash(&self, account: &Account, password: &Password) {
        let result = async {
            let new_hash = self.hasher.hash(password).await?;
            self.users
                .replace_password_hash(account.user.id, &account.password_hash, &new_hash)
                .await?;
            Ok::<(), AuthError>(())
        }
        .await;

        if let Err(error) = result {
            tracing::warn!(user_id = account.user.id.0, error = %error, "could not upgrade password hash");
        }
    }
}

/// Seconds from `now` to `until`, rounded up and at least 1, for a `Retry-After` header: a client
/// that waits that long finds the lock gone.
fn seconds_until(now: OffsetDateTime, until: OffsetDateTime) -> u64 {
    let remaining = until - now;
    let secs = remaining.whole_seconds() + i64::from(remaining.subsec_nanoseconds() > 0);
    u64::try_from(secs).map_or(1, |secs| secs.max(1))
}
