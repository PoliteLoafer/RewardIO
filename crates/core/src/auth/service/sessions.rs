use super::{AUDIT, AuthService, new_token};
use crate::auth::account::{Account, Login, User, UserId, UserStatus};
use crate::auth::error::AuthError;
use crate::auth::password::{Password, Verification};
use crate::auth::token::SecretToken;

/// A successful sign-in: the user and the token for the session cookie.
#[derive(Debug)]
pub struct SignedIn {
    pub user: User,
    pub token: SecretToken,
}

/// What checking a login and password found out.
enum Credentials {
    Valid {
        account: Account,
        needs_rehash: bool,
    },
    Invalid,
}

impl AuthService {
    /// Checks the credentials and starts a session.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidCredentials`] for an unknown login or a wrong password,
    /// [`AuthError::AccountBlocked`] only with the right one, [`AuthError::TooManyAttempts`] while
    /// the login is locked, [`AuthError::Busy`] when hashing is at capacity.
    pub async fn sign_in(&self, login: &str, password: &Password) -> Result<SignedIn, AuthError> {
        // No account has a login that sign-up refuses, so such input needs no lookup.
        let Ok(login) = Login::parse(login) else {
            return Err(AuthError::InvalidCredentials);
        };
        if !password.is_plausible() {
            return Err(AuthError::InvalidCredentials);
        }

        // Counted before the password is checked, so parallel guesses cannot slip past the limit.
        self.admit_attempt(&login).await?;
        let outcome = self.check_credentials(&login, password).await;
        let Credentials::Valid {
            account,
            needs_rehash,
        } = self.settle_attempt(&login, outcome).await?
        else {
            return Err(AuthError::InvalidCredentials);
        };
        self.store.reset_attempts(&login).await?;
        let user_id = account.user.id.0;

        // Checked only after the password, so the status is not revealed to someone guessing.
        if account.user.status == UserStatus::Blocked {
            tracing::info!(target: AUDIT, user_id, "sign-in refused: account blocked");
            return Err(AuthError::AccountBlocked);
        }
        if needs_rehash {
            self.upgrade_hash(&account, password).await;
        }

        let token = new_token()?;
        let session = self
            .policies
            .sessions
            .start(token.hash(), account.user.id, self.clock.now());
        let opened = self
            .store
            .open_session(&session, account.password_version)
            .await?;
        if !opened {
            tracing::info!(target: AUDIT, user_id, "sign-in refused: password changed meanwhile");
            return Err(AuthError::InvalidCredentials);
        }

        tracing::info!(target: AUDIT, user_id, "signed in");
        Ok(SignedIn {
            user: account.user,
            token,
        })
    }

    /// Returns the user of a live session, or `None` for a missing, expired or revoked one.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage fails.
    pub async fn authenticate(&self, token: &str) -> Result<Option<User>, AuthError> {
        let Some(token) = SecretToken::parse(token) else {
            return Ok(None);
        };
        let token_hash = token.hash();
        // The user is read on every request, so a block or a changed role takes effect at once.
        let Some((session, user)) = self.store.find_session(&token_hash).await? else {
            return Ok(None);
        };

        let now = self.clock.now();
        let live = self.policies.sessions.is_live(&session, now);
        if !live || user.status != UserStatus::Active {
            self.store.end_session(&token_hash).await?;
            return Ok(None);
        }
        if session.needs_touch(now) {
            self.store.touch_session(&token_hash, now).await?;
        }
        Ok(Some(user))
    }

    /// Ends one session. An unknown token is not an error.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage fails.
    pub async fn sign_out(&self, token: &str) -> Result<(), AuthError> {
        if let Some(token) = SecretToken::parse(token) {
            self.store.end_session(&token.hash()).await?;
        }
        Ok(())
    }

    /// Ends every session of the user.
    ///
    /// # Errors
    ///
    /// Returns an error if the storage fails.
    pub async fn sign_out_everywhere(&self, user_id: UserId) -> Result<(), AuthError> {
        self.store.end_sessions_of(user_id).await?;
        tracing::info!(target: AUDIT, user_id = user_id.0, "signed out everywhere");
        Ok(())
    }

    /// An error here means that the password was not checked.
    async fn check_credentials(
        &self,
        login: &Login,
        password: &Password,
    ) -> Result<Credentials, AuthError> {
        // The typed login is not logged: people sometimes type their password into that field.
        let Some(account) = self.store.find_account_by_login(login).await? else {
            self.hasher.verify_dummy(password).await?;
            tracing::info!(target: AUDIT, "sign-in failed: unknown login");
            return Ok(Credentials::Invalid);
        };

        match self.hasher.verify(password, &account.password_hash).await? {
            Verification::Valid { needs_rehash } => Ok(Credentials::Valid {
                account,
                needs_rehash,
            }),
            Verification::Invalid => {
                let user_id = account.user.id.0;
                tracing::info!(target: AUDIT, user_id, "sign-in failed: wrong password");
                Ok(Credentials::Invalid)
            }
        }
    }

    /// Replaces an outdated hash. Failing here must not fail the sign-in, so errors are logged.
    async fn upgrade_hash(&self, account: &Account, password: &Password) {
        let result = async {
            let new_hash = self.hasher.hash(password).await?;
            self.store
                .upgrade_password_hash(account.user.id, &account.password_hash, &new_hash)
                .await?;
            Ok::<(), AuthError>(())
        }
        .await;

        if let Err(error) = result {
            let user_id = account.user.id.0;
            tracing::warn!(user_id, error = %error, "could not upgrade password hash");
        }
    }
}
