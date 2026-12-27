use async_trait::async_trait;
use rewardio_core::Clock;
use rewardio_core::auth::{
    Email, HashError, LinkPurpose, MailError, Mailer, Password, PasswordHash, PasswordHasher,
    SecretToken, Verification,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use time::{Duration, OffsetDateTime};

/// Locks a mutex even if a test panicked while holding it: that test has already failed.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A clock that stands still until a test moves it.
#[derive(Debug)]
pub struct ManualClock(Mutex<OffsetDateTime>);

impl ManualClock {
    #[must_use]
    pub fn starting_at(now: OffsetDateTime) -> Self {
        Self(Mutex::new(now))
    }

    pub fn advance(&self, by: Duration) {
        *lock(&self.0) += by;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *lock(&self.0)
    }
}

/// A hasher whose hashes can be read: `fake:<password>`. A stored `outdated:<password>` stands for
/// a hash made with an old pepper or cost.
#[derive(Debug, Default)]
pub struct FakeHasher {
    busy: AtomicBool,
    dummy_checks: AtomicUsize,
}

impl FakeHasher {
    /// While `busy`, every call is refused with [`HashError::Busy`].
    pub fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Ordering::SeqCst);
    }

    /// How many times the work of a check was done for an unknown login.
    #[must_use]
    pub fn dummy_checks(&self) -> usize {
        self.dummy_checks.load(Ordering::SeqCst)
    }

    fn admit(&self) -> Result<(), HashError> {
        if self.busy.load(Ordering::SeqCst) {
            Err(HashError::Busy)
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl PasswordHasher for FakeHasher {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError> {
        self.admit()?;
        Ok(PasswordHash::new(format!("fake:{}", password.expose())))
    }

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError> {
        self.admit()?;
        Ok(match hash.as_str().split_once(':') {
            Some((kind, stored)) if stored == password.expose() => Verification::Valid {
                needs_rehash: kind == "outdated",
            },
            _ => Verification::Invalid,
        })
    }

    async fn verify_dummy(&self, _password: &Password) -> Result<(), HashError> {
        self.admit()?;
        self.dummy_checks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// An email a [`RecordingMailer`] took.
#[derive(Clone, Debug)]
pub struct SentEmail {
    pub to: String,
    pub purpose: LinkPurpose,
    /// The token of the link, in its text form.
    pub token: String,
}

/// A mailer that keeps what it sends.
#[derive(Debug, Default)]
pub struct RecordingMailer {
    sent: Mutex<Vec<SentEmail>>,
    failure: Mutex<Option<MailError>>,
}

impl RecordingMailer {
    /// Makes every email fail with `failure`, until called with `None`.
    pub fn fail_with(&self, failure: Option<MailError>) {
        *lock(&self.failure) = failure;
    }

    #[must_use]
    pub fn sent(&self) -> Vec<SentEmail> {
        lock(&self.sent).clone()
    }

    /// The last email for `purpose` sent to `to`.
    #[must_use]
    pub fn last(&self, to: &str, purpose: LinkPurpose) -> Option<SentEmail> {
        lock(&self.sent)
            .iter()
            .rfind(|email| email.to == to && email.purpose == purpose)
            .cloned()
    }
}

#[async_trait]
impl Mailer for RecordingMailer {
    async fn send_link(
        &self,
        to: &Email,
        purpose: LinkPurpose,
        token: &SecretToken,
    ) -> Result<(), MailError> {
        match &*lock(&self.failure) {
            Some(MailError::Rejected(message)) => Err(MailError::Rejected(message.clone())),
            Some(MailError::Unavailable(message)) => Err(MailError::Unavailable(message.clone())),
            None => {
                lock(&self.sent).push(SentEmail {
                    to: to.as_str().to_string(),
                    purpose,
                    token: token.encode(),
                });
                Ok(())
            }
        }
    }
}
