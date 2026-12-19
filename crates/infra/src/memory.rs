//! In-memory repositories with the same contracts as the PostgreSQL ones, for tests. Data lives
//! as long as the value. Compiled only with the `memory` feature.

use async_trait::async_trait;
use rewardio_core::{
    Account, Admission, LockoutPolicy, LoginAttemptRepository, LoginAttempts, NewUser,
    PasswordHash, RepositoryError, Session, SessionRepository, SessionTokenHash, User, UserId,
    UserRepository, UserStatus,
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
}

#[derive(Debug, Default)]
pub struct InMemorySessionRepository {
    sessions: Mutex<HashMap<SessionTokenHash, Session>>,
}

#[async_trait]
impl SessionRepository for InMemorySessionRepository {
    async fn create(&self, session: &Session) -> Result<(), RepositoryError> {
        lock(&self.sessions)?.insert(session.token_hash, session.clone());
        Ok(())
    }

    async fn find(
        &self,
        token_hash: &SessionTokenHash,
    ) -> Result<Option<Session>, RepositoryError> {
        Ok(lock(&self.sessions)?.get(token_hash).cloned())
    }

    async fn touch(
        &self,
        token_hash: &SessionTokenHash,
        at: OffsetDateTime,
    ) -> Result<(), RepositoryError> {
        if let Some(session) = lock(&self.sessions)?.get_mut(token_hash) {
            session.last_seen_at = at;
        }
        Ok(())
    }

    async fn delete(&self, token_hash: &SessionTokenHash) -> Result<(), RepositoryError> {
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
