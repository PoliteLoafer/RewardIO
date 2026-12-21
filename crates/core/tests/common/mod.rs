//! In-memory doubles of the auth repositories, a predictable hasher and a clock tests can move.

#![expect(
    clippy::unwrap_used,
    reason = "test doubles: a failed unwrap fails the test that caused it"
)]

use async_trait::async_trait;
use rewardio_core::{
    Account, Admission, AuthServiceImpl, Clock, HashError, LockoutPolicy, LoginAttemptRepository,
    LoginAttempts, NewUser, Password, PasswordHash, PasswordHasher, RepositoryError, Session,
    SessionPolicy, SessionRepository, SessionTokenHash, SignUp, User, UserId, UserRepository,
    UserRole, UserStatus, Verification,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};

pub const PASSWORD: &str = "correct horse battery staple";

#[derive(Debug, Default)]
pub struct MemoryUsers {
    accounts: Mutex<Vec<Account>>,
}

impl MemoryUsers {
    pub fn insert(&self, login: &str, password_hash: &str) -> UserId {
        let mut accounts = self.accounts.lock().unwrap();
        let id = UserId(i32::try_from(accounts.len()).unwrap() + 1);
        accounts.push(Account {
            user: User {
                id,
                login: login.to_string(),
                name: "Test User".to_string(),
                email: format!("{login}@example.com"),
                role: UserRole::User,
                status: UserStatus::Active,
            },
            password_hash: PasswordHash::new(password_hash.to_string()),
        });
        id
    }

    pub fn set_status(&self, id: UserId, status: UserStatus) {
        let mut accounts = self.accounts.lock().unwrap();
        let account = accounts.iter_mut().find(|a| a.user.id == id).unwrap();
        account.user.status = status;
    }

    pub fn hash_of(&self, id: UserId) -> String {
        let accounts = self.accounts.lock().unwrap();
        let account = accounts.iter().find(|a| a.user.id == id).unwrap();
        account.password_hash.as_str().to_string()
    }

    fn find(&self, predicate: impl Fn(&Account) -> bool) -> Option<Account> {
        self.accounts
            .lock()
            .unwrap()
            .iter()
            .find(|a| predicate(a))
            .cloned()
    }
}

#[async_trait]
impl UserRepository for MemoryUsers {
    async fn create(&self, user: NewUser) -> Result<User, RepositoryError> {
        if self
            .find(|a| a.user.login == user.login || a.user.email == user.email)
            .is_some()
        {
            return Err(RepositoryError::Conflict("taken".to_string()));
        }
        let id = self.insert(&user.login, user.password_hash.as_str());
        let mut accounts = self.accounts.lock().unwrap();
        let account = accounts.iter_mut().find(|a| a.user.id == id).unwrap();
        account.user.name = user.name;
        account.user.email = user.email;
        account.user.role = user.role;
        Ok(account.user.clone())
    }

    async fn find_by_id(&self, id: UserId) -> Result<Option<User>, RepositoryError> {
        Ok(self.find(|a| a.user.id == id).map(|a| a.user))
    }

    async fn find_account_by_login(&self, login: &str) -> Result<Option<Account>, RepositoryError> {
        Ok(self.find(|a| a.user.login == login))
    }

    async fn find_account_by_id(&self, id: UserId) -> Result<Option<Account>, RepositoryError> {
        Ok(self.find(|a| a.user.id == id))
    }

    async fn replace_password_hash(
        &self,
        id: UserId,
        current: &PasswordHash,
        new: &PasswordHash,
    ) -> Result<bool, RepositoryError> {
        let mut accounts = self.accounts.lock().unwrap();
        let account = accounts.iter_mut().find(|a| a.user.id == id);
        match account {
            Some(account) if account.password_hash == *current => {
                account.password_hash = new.clone();
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}

#[derive(Debug, Default)]
pub struct MemorySessions {
    sessions: Mutex<HashMap<SessionTokenHash, Session>>,
}

impl MemorySessions {
    pub fn count_for(&self, user_id: UserId) -> usize {
        let sessions = self.sessions.lock().unwrap();
        sessions.values().filter(|s| s.user_id == user_id).count()
    }

    pub fn get(&self, token_hash: &SessionTokenHash) -> Option<Session> {
        self.sessions.lock().unwrap().get(token_hash).cloned()
    }
}

#[async_trait]
impl SessionRepository for MemorySessions {
    async fn create(&self, session: &Session) -> Result<(), RepositoryError> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.insert(session.token_hash, session.clone());
        Ok(())
    }

    async fn find(
        &self,
        token_hash: &SessionTokenHash,
    ) -> Result<Option<Session>, RepositoryError> {
        Ok(self.get(token_hash))
    }

    async fn touch(
        &self,
        token_hash: &SessionTokenHash,
        at: OffsetDateTime,
    ) -> Result<(), RepositoryError> {
        if let Some(session) = self.sessions.lock().unwrap().get_mut(token_hash) {
            session.last_seen_at = at;
        }
        Ok(())
    }

    async fn delete(&self, token_hash: &SessionTokenHash) -> Result<(), RepositoryError> {
        self.sessions.lock().unwrap().remove(token_hash);
        Ok(())
    }

    async fn delete_for_user(&self, user_id: UserId) -> Result<(), RepositoryError> {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| s.user_id != user_id);
        Ok(())
    }

    async fn delete_expired(
        &self,
        now: OffsetDateTime,
        idle_since: OffsetDateTime,
    ) -> Result<u64, RepositoryError> {
        let mut sessions = self.sessions.lock().unwrap();
        let before = sessions.len();
        sessions.retain(|_, s| s.expires_at > now && s.last_seen_at > idle_since);
        Ok(u64::try_from(before - sessions.len()).unwrap())
    }
}

#[derive(Debug, Default)]
pub struct MemoryAttempts {
    attempts: Mutex<HashMap<String, (LoginAttempts, OffsetDateTime)>>,
}

impl MemoryAttempts {
    pub fn failures(&self, login_key: &str) -> u32 {
        let attempts = self.attempts.lock().unwrap();
        attempts.get(login_key).map_or(0, |(a, _)| a.failures)
    }
}

#[async_trait]
impl LoginAttemptRepository for MemoryAttempts {
    async fn admit(
        &self,
        login_key: &str,
        now: OffsetDateTime,
        policy: &LockoutPolicy,
    ) -> Result<Admission, RepositoryError> {
        let mut attempts = self.attempts.lock().unwrap();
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
        self.attempts.lock().unwrap().remove(login_key);
        Ok(())
    }

    async fn delete_stale(&self, before: OffsetDateTime) -> Result<u64, RepositoryError> {
        let mut attempts = self.attempts.lock().unwrap();
        let count = attempts.len();
        attempts.retain(|_, (_, updated_at)| *updated_at >= before);
        Ok(u64::try_from(count - attempts.len()).unwrap())
    }
}

/// Hashes are `fake:<password>`; `outdated:<password>` stands for a hash made with an old pepper
/// or cost.
#[derive(Debug, Default)]
pub struct FakeHasher {
    pub dummy_checks: AtomicUsize,
    pub busy: AtomicBool,
}

#[async_trait]
impl PasswordHasher for FakeHasher {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError> {
        if self.busy.load(Ordering::SeqCst) {
            return Err(HashError::Busy);
        }
        Ok(PasswordHash::new(format!("fake:{}", password.expose())))
    }

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError> {
        let verification = match hash.as_str().split_once(':') {
            Some(("fake", stored)) if stored == password.expose() => Verification::Valid {
                needs_rehash: false,
            },
            Some(("outdated", stored)) if stored == password.expose() => {
                Verification::Valid { needs_rehash: true }
            }
            _ => Verification::Invalid,
        };
        Ok(verification)
    }

    async fn verify_dummy(&self, _password: &Password) -> Result<(), HashError> {
        self.dummy_checks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[derive(Debug)]
pub struct ManualClock(Mutex<OffsetDateTime>);

impl ManualClock {
    pub fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().unwrap()
    }
}

pub struct Fixture {
    pub service: AuthServiceImpl,
    pub users: Arc<MemoryUsers>,
    pub sessions: Arc<MemorySessions>,
    pub attempts: Arc<MemoryAttempts>,
    pub hasher: Arc<FakeHasher>,
    pub clock: Arc<ManualClock>,
}

/// Sessions idle out after 10 minutes and end after an hour.
pub fn fixture() -> Fixture {
    let users = Arc::new(MemoryUsers::default());
    let sessions = Arc::new(MemorySessions::default());
    let attempts = Arc::new(MemoryAttempts::default());
    let hasher = Arc::new(FakeHasher::default());
    let clock = Arc::new(ManualClock(Mutex::new(
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
    )));
    let service = AuthServiceImpl {
        users: Arc::clone(&users) as Arc<dyn UserRepository>,
        sessions: Arc::clone(&sessions) as Arc<dyn SessionRepository>,
        login_attempts: Arc::clone(&attempts) as Arc<dyn LoginAttemptRepository>,
        hasher: Arc::clone(&hasher) as Arc<dyn PasswordHasher>,
        clock: Arc::clone(&clock) as Arc<dyn Clock>,
        session_policy: SessionPolicy::from_secs(600, 3600).unwrap(),
        lockout_policy: LockoutPolicy::DEFAULT,
    };
    Fixture {
        service,
        users,
        sessions,
        attempts,
        hasher,
        clock,
    }
}

pub fn password(text: &str) -> Password {
    Password::new(text.to_string())
}

pub fn sign_up_request(login: &str, email: &str) -> SignUp {
    SignUp {
        login: login.to_string(),
        password: password(PASSWORD),
        name: "Alice Smith".to_string(),
        email: email.to_string(),
    }
}
