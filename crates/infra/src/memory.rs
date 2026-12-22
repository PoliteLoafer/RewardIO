//! In-memory repositories with the same contracts as the PostgreSQL ones, and a mailer that
//! keeps what it sends, for tests. Data lives as long as the value. Compiled only with the
//! `memory` feature.

use async_trait::async_trait;
use rewardio_core::{
    Account, Admission, EMAIL_LINK_WINDOW, EmailLink, EmailLinkPolicy, EmailLinkRepository,
    LinkPurpose, LockoutPolicy, LoginAttemptRepository, LoginAttempts, MailError, Mailer, NewUser,
    PasswordHash, RepositoryError, SecretToken, Session, SessionRepository, TokenHash, User,
    UserId, UserRepository, UserStatus,
};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use time::OffsetDateTime;

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, RepositoryError> {
    mutex.lock().map_err(|_poisoned| {
        RepositoryError::Infrastructure("in-memory store is poisoned".to_string())
    })
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

#[derive(Debug, Default)]
pub struct InMemoryUserRepository {
    accounts: Mutex<Vec<Account>>,
}

impl InMemoryUserRepository {
    /// Sets a user's status, which the API cannot do yet.
    ///
    /// # Errors
    ///
    /// Returns [`RepositoryError::NotFound`] for an unknown user.
    pub fn set_status(&self, id: UserId, status: UserStatus) -> Result<(), RepositoryError> {
        let mut accounts = lock(&self.accounts)?;
        let account = accounts
            .iter_mut()
            .find(|account| account.user.id == id)
            .ok_or_else(|| RepositoryError::NotFound(format!("user {}", id.0)))?;
        account.user.status = status;
        Ok(())
    }

    fn find(
        &self,
        predicate: impl Fn(&Account) -> bool,
    ) -> Result<Option<Account>, RepositoryError> {
        Ok(lock(&self.accounts)?.iter().find(|a| predicate(a)).cloned())
    }
}

#[async_trait]
impl UserRepository for InMemoryUserRepository {
    async fn create(&self, user: NewUser) -> Result<User, RepositoryError> {
        let mut accounts = lock(&self.accounts)?;
        if accounts
            .iter()
            .any(|a| a.user.login == user.login || a.user.email == user.email)
        {
            return Err(RepositoryError::Conflict(
                "login or email already exists".to_string(),
            ));
        }

        let id = i32::try_from(accounts.len() + 1)
            .map_err(|_overflow| RepositoryError::Infrastructure("too many users".to_string()))?;
        let created = User {
            id: UserId(id),
            login: user.login,
            name: user.name,
            email: user.email,
            email_verified: false,
            role: user.role,
            status: UserStatus::Active,
        };
        accounts.push(Account {
            user: created.clone(),
            password_hash: user.password_hash,
        });
        Ok(created)
    }

    async fn find_by_id(&self, id: UserId) -> Result<Option<User>, RepositoryError> {
        Ok(self.find(|a| a.user.id == id)?.map(|a| a.user))
    }

    async fn find_by_email(&self, email: &str) -> Result<Option<User>, RepositoryError> {
        Ok(self.find(|a| a.user.email == email)?.map(|a| a.user))
    }

    async fn find_account_by_login(&self, login: &str) -> Result<Option<Account>, RepositoryError> {
        self.find(|a| a.user.login == login)
    }

    async fn find_account_by_id(&self, id: UserId) -> Result<Option<Account>, RepositoryError> {
        self.find(|a| a.user.id == id)
    }

    async fn replace_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<bool, RepositoryError> {
        let mut accounts = lock(&self.accounts)?;
        match accounts.iter_mut().find(|a| a.user.id == id) {
            Some(account) if account.password_hash == *current => {
                account.password_hash = new.clone();
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    async fn set_password_hash(
        &self,
        id: UserId,
        new: &PasswordHash,
    ) -> Result<(), RepositoryError> {
        let mut accounts = lock(&self.accounts)?;
        if let Some(account) = accounts.iter_mut().find(|a| a.user.id == id) {
            account.password_hash = new.clone();
        }
        Ok(())
    }

    async fn mark_email_verified(
        &self,
        id: UserId,
        email: &str,
        _at: OffsetDateTime,
    ) -> Result<bool, RepositoryError> {
        let mut accounts = lock(&self.accounts)?;
        match accounts
            .iter_mut()
            .find(|a| a.user.id == id && a.user.email == email)
        {
            Some(account) => {
                account.user.email_verified = true;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

#[derive(Debug, Default)]
pub struct InMemorySessionRepository {
    sessions: Mutex<HashMap<TokenHash, Session>>,
}

#[async_trait]
impl SessionRepository for InMemorySessionRepository {
    async fn create(&self, session: &Session) -> Result<(), RepositoryError> {
        lock(&self.sessions)?.insert(session.token_hash, session.clone());
        Ok(())
    }

    async fn find(&self, token_hash: &TokenHash) -> Result<Option<Session>, RepositoryError> {
        Ok(lock(&self.sessions)?.get(token_hash).cloned())
    }

    async fn touch(
        &self,
        token_hash: &TokenHash,
        at: OffsetDateTime,
    ) -> Result<(), RepositoryError> {
        if let Some(session) = lock(&self.sessions)?.get_mut(token_hash) {
            session.last_seen_at = at;
        }
        Ok(())
    }

    async fn delete(&self, token_hash: &TokenHash) -> Result<(), RepositoryError> {
        lock(&self.sessions)?.remove(token_hash);
        Ok(())
    }

    async fn delete_for_user(&self, user_id: UserId) -> Result<(), RepositoryError> {
        lock(&self.sessions)?.retain(|_, session| session.user_id != user_id);
        Ok(())
    }

    async fn delete_expired(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, RepositoryError> {
        let mut sessions = lock(&self.sessions)?;
        let before = sessions.len();
        sessions.retain(|_, s| s.expires_at > now && s.last_seen_at > idle_since);
        Ok(count(before - sessions.len()))
    }
}

#[derive(Debug, Default)]
pub struct InMemoryLoginAttemptRepository {
    /// The attempts of each login and when they last changed.
    attempts: Mutex<HashMap<String, (LoginAttempts, OffsetDateTime)>>,
}

#[async_trait]
impl LoginAttemptRepository for InMemoryLoginAttemptRepository {
    async fn admit(
        &self,
        login_key: &str,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, RepositoryError> {
        let mut attempts = lock(&self.attempts)?;
        let (current, updated_at) = attempts
            .get(login_key)
            .copied()
            .unwrap_or((LoginAttempts::default(), now));
        let (admission, next) = policy.admit(current, now);
        let updated_at = if next == current { updated_at } else { now };
        attempts.insert(login_key.to_string(), (next, updated_at));
        Ok(admission)
    }

    async fn reset(&self, login_key: &str) -> Result<(), RepositoryError> {
        lock(&self.attempts)?.remove(login_key);
        Ok(())
    }

    async fn delete_stale(&self, before: OffsetDateTime) -> Result<u64, RepositoryError> {
        let mut attempts = lock(&self.attempts)?;
        let total = attempts.len();
        attempts.retain(|_, (_, updated_at)| *updated_at >= before);
        Ok(count(total - attempts.len()))
    }
}

#[derive(Debug, Default)]
pub struct InMemoryEmailLinkRepository {
    links: Mutex<HashMap<TokenHash, EmailLink>>,
}

#[async_trait]
impl EmailLinkRepository for InMemoryEmailLinkRepository {
    async fn issue(
        &self,
        link: &EmailLink,
        policy: &EmailLinkPolicy,
    ) -> Result<Admission, RepositoryError> {
        let mut links = lock(&self.links)?;
        let sent: Vec<OffsetDateTime> = links
            .values()
            .filter(|l| l.user_id == link.user_id && l.purpose == link.purpose)
            .filter(|l| l.created_at > link.created_at - EMAIL_LINK_WINDOW)
            .map(|l| l.created_at)
            .collect();
        let admission = policy.admit(&sent, link.created_at);
        if admission == Admission::Allowed {
            links.insert(link.token_hash, link.clone());
        }
        Ok(admission)
    }

    async fn find(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError> {
        let links = lock(&self.links)?;
        Ok(links
            .get(token_hash)
            .filter(|link| link.purpose == purpose)
            .cloned())
    }

    async fn take(
        &self,
        token_hash: &TokenHash,
        purpose: LinkPurpose,
    ) -> Result<Option<EmailLink>, RepositoryError> {
        let mut links = lock(&self.links)?;
        if links
            .get(token_hash)
            .is_some_and(|link| link.purpose == purpose)
        {
            Ok(links.remove(token_hash))
        } else {
            Ok(None)
        }
    }

    async fn delete_for_user(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
    ) -> Result<(), RepositoryError> {
        lock(&self.links)?.retain(|_, l| l.user_id != user_id || l.purpose != purpose);
        Ok(())
    }

    async fn delete_created_before(&self, before: OffsetDateTime) -> Result<u64, RepositoryError> {
        let mut links = lock(&self.links)?;
        let total = links.len();
        links.retain(|_, l| l.created_at >= before);
        Ok(count(total - links.len()))
    }
}

/// An email the [`RecordingMailer`] was asked to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentLink {
    pub to: String,
    pub purpose: LinkPurpose,
    /// The token in its text form, as the link carries it.
    pub token: String,
}

/// Keeps the emails instead of sending them, so tests can follow the links.
#[derive(Debug, Default)]
pub struct RecordingMailer {
    sent: Mutex<Vec<SentLink>>,
}

impl RecordingMailer {
    /// Every email sent so far, oldest first.
    ///
    /// # Panics
    ///
    /// Panics if a thread panicked while sending, which fails the test anyway.
    #[must_use]
    pub fn sent(&self) -> Vec<SentLink> {
        self.sent
            .lock()
            .expect("no test thread panicked while holding the mailer lock")
            .clone()
    }

    /// The token of the last email for `purpose` sent to `to`.
    #[must_use]
    pub fn last_token(&self, to: &str, purpose: LinkPurpose) -> Option<String> {
        self.sent()
            .into_iter()
            .rev()
            .find(|sent| sent.to == to && sent.purpose == purpose)
            .map(|sent| sent.token)
    }
}

#[async_trait]
impl Mailer for RecordingMailer {
    async fn send_link(
        &self,
        to: &str,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<(), MailError> {
        let mut sent = self
            .sent
            .lock()
            .map_err(|_poisoned| MailError::Failed("recording mailer is poisoned".to_string()))?;
        sent.push(SentLink {
            to: to.to_string(),
            purpose,
            token: token.encode(),
        });
        Ok(())
    }
}
