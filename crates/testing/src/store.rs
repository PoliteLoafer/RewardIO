use crate::adapters::lock;
use async_trait::async_trait;
use rewardio_core::StoreError;
use rewardio_core::auth::{
    Account, AccountStore, Admission, Delivery, DeliveryPolicy, DueEmail, Email, EmailId,
    EmailLimits, EmailStore, LinkPurpose, LockoutPolicy, Login, LoginAttemptStore, LoginAttempts,
    NewAccount, PasswordChange, PasswordHash, PasswordVersion, Session, SessionStore, TokenHash,
    User, UserId, UserStatus,
};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use time::OffsetDateTime;

/// The auth storage in memory, with the same contract as the PostgreSQL one. Every method holds
/// one lock from start to end, so each is atomic. The data lives as long as the value.
#[derive(Debug, Default)]
pub struct MemoryAuthStore {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    accounts: Vec<Account>,
    sessions: HashMap<TokenHash, Session>,
    attempts: HashMap<Login, (LoginAttempts, OffsetDateTime)>,
    emails: Vec<QueuedEmail>,
    links: HashMap<TokenHash, Link>,
    failure: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EmailState {
    Pending,
    Sent,
    Failed,
    Cancelled,
}

#[derive(Debug)]
struct QueuedEmail {
    id: EmailId,
    user_id: UserId,
    purpose: LinkPurpose,
    state: EmailState,
    attempts: u32,
    requested_at: OffsetDateTime,
    next_attempt_at: OffsetDateTime,
}

#[derive(Debug)]
struct Link {
    user_id: UserId,
    purpose: LinkPurpose,
    email: Email,
    expires_at: OffsetDateTime,
}

/// What tests look at and set up directly, because the service has no operation for it.
impl MemoryAuthStore {
    /// Makes every call fail with [`StoreError::Unavailable`], as if the database were down.
    pub fn break_down(&self, message: &str) {
        lock(&self.state).failure = Some(message.to_string());
    }

    #[must_use]
    pub fn account(&self, login: &str) -> Option<Account> {
        let state = lock(&self.state);
        let found = |a: &&Account| a.user.login.as_str() == login;
        state.accounts.iter().find(found).cloned()
    }

    /// Changes a stored account in place, for example to block the user.
    pub fn edit_account(&self, id: UserId, edit: impl FnOnce(&mut Account)) {
        let mut state = lock(&self.state);
        if let Some(account) = state.accounts.iter_mut().find(|a| a.user.id == id) {
            edit(account);
        }
    }

    #[must_use]
    pub fn session(&self, token_hash: &TokenHash) -> Option<Session> {
        lock(&self.state).sessions.get(token_hash).cloned()
    }

    #[must_use]
    pub fn session_count(&self, user_id: UserId) -> usize {
        let state = lock(&self.state);
        let sessions = state.sessions.values();
        sessions.filter(|s| s.user_id == user_id).count()
    }

    #[must_use]
    pub fn failed_attempts(&self, login: &str) -> u32 {
        let state = lock(&self.state);
        let mut attempts = state.attempts.iter();
        attempts
            .find(|(key, _)| key.as_str() == login)
            .map_or(0, |(_, (attempts, _))| attempts.failures)
    }

    /// How many emails and links are stored, whatever their state.
    #[must_use]
    pub fn email_and_link_count(&self) -> (usize, usize) {
        let state = lock(&self.state);
        (state.emails.len(), state.links.len())
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, StoreError> {
        let state = lock(&self.state);
        match &state.failure {
            Some(message) => Err(StoreError::Unavailable(message.clone())),
            None => Ok(state),
        }
    }
}

impl State {
    fn account_mut(&mut self, id: UserId) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.user.id == id)
    }

    fn find(&self, predicate: impl Fn(&Account) -> bool) -> Option<Account> {
        self.accounts.iter().find(|a| predicate(a)).cloned()
    }

    /// The user of a live link, if they still have the address it went to.
    fn link_user(
        &self,
        link: &TokenHash,
        purpose: LinkPurpose,
        now: OffsetDateTime,
    ) -> Option<User> {
        let link = self.links.get(link)?;
        if link.purpose != purpose || link.expires_at <= now {
            return None;
        }
        self.find(|a| a.user.id == link.user_id && a.user.email == link.email)
            .map(|account| account.user)
    }

    fn queue(&mut self, user_id: UserId, purpose: LinkPurpose, now: OffsetDateTime) {
        let next_id = self.emails.iter().map(|e| e.id.0).max().unwrap_or(0) + 1;
        self.emails.push(QueuedEmail {
            id: EmailId(next_id),
            user_id,
            purpose,
            state: EmailState::Pending,
            attempts: 0,
            requested_at: now,
            next_attempt_at: now,
        });
    }

    fn cancel_emails(&mut self, user_id: UserId, purpose: LinkPurpose) {
        for email in &mut self.emails {
            if email.user_id == user_id
                && email.purpose == purpose
                && email.state == EmailState::Pending
            {
                email.state = EmailState::Cancelled;
            }
        }
        self.links
            .retain(|_, link| link.user_id != user_id || link.purpose != purpose);
    }

    fn end_sessions_of(&mut self, user_id: UserId) {
        self.sessions.retain(|_, s| s.user_id != user_id);
    }
}

fn set_new_password(account: &mut Account, hash: &PasswordHash) {
    account.password_hash = hash.clone();
    account.password_version = PasswordVersion(account.password_version.0 + 1);
}

fn count(before: usize, after: usize) -> u64 {
    u64::try_from(before - after).unwrap_or(u64::MAX)
}

#[async_trait]
impl AccountStore for MemoryAuthStore {
    async fn create_account(
        &self,
        account: &NewAccount,
        now: OffsetDateTime,
    ) -> Result<User, StoreError> {
        let mut state = self.state()?;
        let taken = |a: &Account| a.user.login == account.login || a.user.email == account.email;
        if state.find(taken).is_some() {
            return Err(StoreError::Conflict("login or email".to_string()));
        }

        let id = i32::try_from(state.accounts.len() + 1)
            .map_err(|_overflow| StoreError::Unavailable("too many accounts".to_string()))?;
        let user = User {
            id: UserId(id),
            login: account.login.clone(),
            name: account.name.clone(),
            email: account.email.clone(),
            email_verified: false,
            role: account.role,
            status: UserStatus::Active,
        };
        state.accounts.push(Account {
            user: user.clone(),
            password_hash: account.password_hash.clone(),
            password_version: PasswordVersion(1),
        });
        state.queue(user.id, LinkPurpose::VerifyEmail, now);
        Ok(user)
    }

    async fn find_account(&self, id: UserId) -> Result<Option<Account>, StoreError> {
        Ok(self.state()?.find(|a| a.user.id == id))
    }

    async fn find_account_by_login(&self, login: &Login) -> Result<Option<Account>, StoreError> {
        Ok(self.state()?.find(|a| a.user.login == *login))
    }

    async fn find_user_by_email(&self, email: &Email) -> Result<Option<User>, StoreError> {
        let account = self.state()?.find(|a| a.user.email == *email);
        Ok(account.map(|a| a.user))
    }

    async fn find_link_user(
        &self,
        link: &TokenHash,
        purpose: LinkPurpose,
        now: OffsetDateTime,
    ) -> Result<Option<User>, StoreError> {
        Ok(self.state()?.link_user(link, purpose, now))
    }

    async fn upgrade_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<(), StoreError> {
        let mut state = self.state()?;
        if let Some(account) = state.account_mut(id)
            && account.password_hash == *current
        {
            account.password_hash = new.clone();
        }
        Ok(())
    }

    async fn change_password(&self, change: PasswordChange<'_>) -> Result<bool, StoreError> {
        let mut state = self.state()?;
        let user_id = change.session.user_id;
        let Some(account) = state.account_mut(user_id) else {
            return Ok(false);
        };
        if account.password_version != change.current_version
            || account.user.status != UserStatus::Active
        {
            return Ok(false);
        }

        set_new_password(account, change.new_hash);
        state.end_sessions_of(user_id);
        state.cancel_emails(user_id, LinkPurpose::ResetPassword);
        state
            .sessions
            .insert(change.session.token_hash, change.session.clone());
        Ok(true)
    }

    async fn reset_password(
        &self,
        link: &TokenHash,
        new_hash: &PasswordHash,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut state = self.state()?;
        let Some(user) = state.link_user(link, LinkPurpose::ResetPassword, now) else {
            return Ok(false);
        };
        if user.status != UserStatus::Active {
            return Ok(false);
        }

        if let Some(account) = state.account_mut(user.id) {
            set_new_password(account, new_hash);
            account.user.email_verified = true;
        }
        state.end_sessions_of(user.id);
        state.cancel_emails(user.id, LinkPurpose::ResetPassword);
        state.cancel_emails(user.id, LinkPurpose::VerifyEmail);
        state.attempts.remove(&user.login);
        Ok(true)
    }

    async fn verify_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
    ) -> Result<Option<UserId>, StoreError> {
        let mut state = self.state()?;
        let Some(user) = state.link_user(link, LinkPurpose::VerifyEmail, now) else {
            return Ok(None);
        };
        if let Some(account) = state.account_mut(user.id) {
            account.user.email_verified = true;
        }
        state.cancel_emails(user.id, LinkPurpose::VerifyEmail);
        Ok(Some(user.id))
    }
}

#[async_trait]
impl SessionStore for MemoryAuthStore {
    async fn open_session(
        &self,
        session: &Session,
        version: PasswordVersion,
    ) -> Result<bool, StoreError> {
        let mut state = self.state()?;
        let current = state.find(|a| {
            a.user.id == session.user_id
                && a.password_version == version
                && a.user.status == UserStatus::Active
        });
        if current.is_some() {
            state.sessions.insert(session.token_hash, session.clone());
        }
        Ok(current.is_some())
    }

    async fn find_session(
        &self,
        token_hash: &TokenHash,
    ) -> Result<Option<(Session, User)>, StoreError> {
        let state = self.state()?;
        let Some(session) = state.sessions.get(token_hash) else {
            return Ok(None);
        };
        let account = state.find(|a| a.user.id == session.user_id);
        Ok(account.map(|a| (session.clone(), a.user)))
    }

    async fn touch_session(
        &self,
        token_hash: &TokenHash,
        at: OffsetDateTime,
    ) -> Result<(), StoreError> {
        if let Some(session) = self.state()?.sessions.get_mut(token_hash) {
            session.last_seen_at = at;
        }
        Ok(())
    }

    async fn end_session(&self, token_hash: &TokenHash) -> Result<(), StoreError> {
        self.state()?.sessions.remove(token_hash);
        Ok(())
    }

    async fn end_sessions_of(&self, user_id: UserId) -> Result<(), StoreError> {
        self.state()?.end_sessions_of(user_id);
        Ok(())
    }

    async fn delete_expired_sessions(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let mut state = self.state()?;
        let before = state.sessions.len();
        state
            .sessions
            .retain(|_, s| s.expires_at > now && s.last_seen_at > idle_since);
        Ok(count(before, state.sessions.len()))
    }
}

#[async_trait]
impl LoginAttemptStore for MemoryAuthStore {
    async fn admit_attempt(
        &self,
        login: &Login,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, StoreError> {
        let mut state = self.state()?;
        let entry = state
            .attempts
            .entry(login.clone())
            .or_insert((LoginAttempts::default(), now));
        let (admission, next) = policy.admit(entry.0, now);
        if next != entry.0 {
            *entry = (next, now);
        }
        Ok(admission)
    }

    async fn withdraw_attempt(&self, login: &Login) -> Result<(), StoreError> {
        if let Some((attempts, _)) = self.state()?.attempts.get_mut(login) {
            *attempts = attempts.withdraw_one();
        }
        Ok(())
    }

    async fn reset_attempts(&self, login: &Login) -> Result<(), StoreError> {
        self.state()?.attempts.remove(login);
        Ok(())
    }

    async fn delete_stale_attempts(&self, before: OffsetDateTime) -> Result<u64, StoreError> {
        let mut state = self.state()?;
        let stored = state.attempts.len();
        state
            .attempts
            .retain(|_, (_, updated_at)| *updated_at >= before);
        Ok(count(stored, state.attempts.len()))
    }
}

#[async_trait]
impl EmailStore for MemoryAuthStore {
    async fn queue_email(
        &self,
        user_id: UserId,
        purpose: LinkPurpose,
        now: OffsetDateTime,
        limits: &EmailLimits,
    ) -> Result<Admission, StoreError> {
        let mut state = self.state()?;
        let requested: Vec<OffsetDateTime> = state
            .emails
            .iter()
            .filter(|e| {
                e.user_id == user_id && e.purpose == purpose && e.state != EmailState::Failed
            })
            .map(|e| e.requested_at)
            .collect();
        let admission = limits.admit(purpose, &requested, now);
        if admission == Admission::Allowed {
            state.queue(user_id, purpose, now);
        }
        Ok(admission)
    }

    async fn claim_email(
        &self,
        link: &TokenHash,
        now: OffsetDateTime,
        policy: &DeliveryPolicy,
    ) -> Result<Option<DueEmail>, StoreError> {
        let mut state = self.state()?;
        let due = state
            .emails
            .iter_mut()
            .filter(|e| {
                e.state == EmailState::Pending
                    && e.attempts < policy.max_attempts
                    && e.next_attempt_at <= now
            })
            .min_by_key(|e| (e.next_attempt_at, e.id.0));
        let Some(email) = due else {
            return Ok(None);
        };
        email.attempts += 1;
        email.next_attempt_at = now + policy.retry_after(email.attempts);
        let (id, user_id, purpose, attempt) =
            (email.id, email.user_id, email.purpose, email.attempts);

        let Some(account) = state.find(|a| a.user.id == user_id) else {
            return Ok(None);
        };
        let to = account.user.email;
        state.links.insert(
            *link,
            Link {
                user_id,
                purpose,
                email: to.clone(),
                expires_at: now + purpose.lifetime(),
            },
        );
        Ok(Some(DueEmail {
            id,
            user_id,
            to,
            purpose,
            attempt,
        }))
    }

    async fn finish_email(&self, id: EmailId, delivery: Delivery) -> Result<(), StoreError> {
        let mut state = self.state()?;
        let pending = |e: &&mut QueuedEmail| e.id == id && e.state == EmailState::Pending;
        if let Some(email) = state.emails.iter_mut().find(pending) {
            email.state = match delivery {
                Delivery::Sent => EmailState::Sent,
                Delivery::Failed => EmailState::Failed,
            };
        }
        Ok(())
    }

    async fn delete_old_emails(
        &self,
        before: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<u64, StoreError> {
        let mut state = self.state()?;
        let stored = state.emails.len() + state.links.len();
        state.emails.retain(|e| e.requested_at >= before);
        state.links.retain(|_, link| link.expires_at > now);
        Ok(count(stored, state.emails.len() + state.links.len()))
    }
}
