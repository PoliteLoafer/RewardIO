//! Every use case of the auth service, against the in-memory store, a fake hasher and a clock that
//! the tests move.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a failed unwrap fails the test that caused it"
)]

use async_trait::async_trait;
use rewardio_core::auth::{
    AuthAdapters, AuthError, AuthPolicies, AuthService, DisplayName, Email, HashError, LinkPurpose,
    Login, MailError, NewPassword, Password, PasswordHash, PasswordHasher, SecretToken,
    SessionPolicy, SignUp, User, UserId, UserRole, UserStatus, Verification,
};
use rewardio_core::{Clock, StoreError};
use rewardio_testing::{FakeHasher, ManualClock, MemoryAuthStore, RecordingMailer};
use std::sync::Arc;
use time::{Duration, OffsetDateTime};
use tokio::sync::Notify;

const PASSWORD: &str = "correct horse battery staple";

struct Fixture {
    service: AuthService,
    store: Arc<MemoryAuthStore>,
    hasher: Arc<FakeHasher>,
    mailer: Arc<RecordingMailer>,
    clock: Arc<ManualClock>,
}

/// Sessions idle out after 10 minutes and end after an hour.
fn fixture() -> Fixture {
    let hasher = Arc::new(FakeHasher::default());
    fixture_with(Arc::clone(&hasher), hasher)
}

/// A fixture whose service hashes through `used`, a wrapper of `hasher`.
fn fixture_with(hasher: Arc<FakeHasher>, used: Arc<dyn PasswordHasher>) -> Fixture {
    let store = Arc::new(MemoryAuthStore::default());
    let mailer = Arc::new(RecordingMailer::default());
    let clock = Arc::new(ManualClock::starting_at(
        OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
    ));
    let service = AuthService::new(
        AuthAdapters {
            store: Arc::<MemoryAuthStore>::clone(&store),
            hasher: used,
            mailer: Arc::<RecordingMailer>::clone(&mailer),
            clock: Arc::<ManualClock>::clone(&clock),
        },
        AuthPolicies::new(SessionPolicy::from_secs(600, 3600).unwrap()),
    );
    Fixture {
        service,
        store,
        hasher,
        mailer,
        clock,
    }
}

impl Fixture {
    /// Signs `login` up with [`PASSWORD`] and the email `<login>@example.com`, and sends the
    /// verification email.
    async fn sign_up(&self, login: &str) -> User {
        let request = sign_up_request(login, &format!("{login}@example.com"));
        let user = self.service.sign_up(request).await.unwrap();
        self.deliver_emails().await;
        user
    }

    async fn sign_in(&self, login: &str, password: &str) -> Result<SecretToken, AuthError> {
        let signed_in = self.service.sign_in(login, &self::password(password)).await;
        signed_in.map(|signed_in| signed_in.token)
    }

    async fn signed_in_alice(&self) -> (User, SecretToken) {
        let user = self.sign_up("alice").await;
        let token = self.sign_in("alice", PASSWORD).await.unwrap();
        (user, token)
    }

    async fn is_signed_in(&self, token: &SecretToken) -> bool {
        let user = self.service.authenticate(&token.encode()).await;
        user.unwrap().is_some()
    }

    async fn change_password(
        &self,
        user: &User,
        current: &str,
        new: &str,
    ) -> Result<SecretToken, AuthError> {
        self.service
            .change_password(user, &password(current), password(new))
            .await
    }

    async fn request_reset(&self, email: &str) {
        let email = Email::parse(email).unwrap();
        self.service.request_password_reset(&email).await.unwrap();
        self.deliver_emails().await;
    }

    async fn reset_password(&self, token: &str, new: &str) -> Result<(), AuthError> {
        self.service.reset_password(token, password(new)).await
    }

    /// Does what the background task does until the queue is empty.
    async fn deliver_emails(&self) {
        while self.service.deliver_next_email().await.unwrap() {}
    }

    /// The token of the last email for `purpose` to `<login>@example.com`.
    fn emailed_token(&self, login: &str, purpose: LinkPurpose) -> String {
        let to = format!("{login}@example.com");
        self.mailer.last(&to, purpose).unwrap().token
    }

    fn emails_sent(&self, purpose: LinkPurpose) -> usize {
        let sent = self.mailer.sent();
        sent.iter().filter(|email| email.purpose == purpose).count()
    }

    fn set_status(&self, id: UserId, status: UserStatus) {
        self.store.edit_account(id, |a| a.user.status = status);
    }

    fn password_hash(&self, login: &str) -> String {
        let account = self.store.account(login).unwrap();
        account.password_hash.as_str().to_string()
    }
}

fn password(text: &str) -> Password {
    Password::new(text.to_string())
}

fn sign_up_request(login: &str, email: &str) -> SignUp {
    let login = Login::parse(login).unwrap();
    let email = Email::parse(email).unwrap();
    let password = NewPassword::check(password(PASSWORD), &login, &email).unwrap();
    SignUp {
        login,
        email,
        name: DisplayName::parse("Alice Smith").unwrap(),
        password,
    }
}

// ---- sign-up ----

#[tokio::test]
async fn sign_up_stores_the_user_with_a_hashed_password() {
    let f = fixture();

    let user = f
        .service
        .sign_up(sign_up_request("  Alice.Smith ", "Alice@Example.COM"))
        .await
        .unwrap();

    assert_eq!(user.login.as_str(), "alice.smith");
    assert_eq!(user.name.as_str(), "Alice Smith");
    assert_eq!(user.email.as_str(), "alice@example.com");
    assert!(!user.email_verified);
    assert_eq!(user.role, UserRole::User);
    assert_eq!(user.status, UserStatus::Active);
    assert_eq!(f.password_hash("alice.smith"), format!("fake:{PASSWORD}"));
}

#[tokio::test]
async fn sign_up_reports_a_taken_login_or_email() {
    let f = fixture();
    f.sign_up("alice").await;

    let same_login = sign_up_request("ALICE", "other@example.com");
    let same_email = sign_up_request("bob", "Alice@example.com");

    for request in [same_login, same_email] {
        let result = f.service.sign_up(request).await;
        assert_eq!(result, Err(AuthError::AlreadyExists));
    }
}

#[tokio::test]
async fn sign_up_reports_busy_when_hashing_is_at_capacity() {
    let f = fixture();
    f.hasher.set_busy(true);

    let request = sign_up_request("alice", "alice@example.com");

    assert_eq!(f.service.sign_up(request).await, Err(AuthError::Busy));
}

// ---- sign-in ----

#[tokio::test]
async fn sign_in_starts_a_session_that_authenticates() {
    let f = fixture();
    let user = f.sign_up("alice").await;

    let token = f.sign_in(" Alice ", PASSWORD).await.unwrap();

    let session = f.store.session(&token.hash()).unwrap();
    assert_eq!(session.user_id, user.id);
    assert_eq!(session.expires_at, f.clock.now() + Duration::hours(1));
    let authenticated = f.service.authenticate(&token.encode()).await;
    assert_eq!(authenticated, Ok(Some(user)));
}

#[tokio::test]
async fn wrong_password_and_unknown_login_fail_the_same_way() {
    let f = fixture();
    f.sign_up("alice").await;

    let wrong_password = f.sign_in("alice", "guess").await;
    let unknown_login = f.sign_in("mallory", PASSWORD).await;

    assert_eq!(wrong_password.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(unknown_login.unwrap_err(), AuthError::InvalidCredentials);
    // The unknown login still paid for a hash check, so it took as long.
    assert_eq!(f.hasher.dummy_checks(), 1);
}

const LOCKED: AuthError = AuthError::TooManyAttempts {
    retry_after_secs: 30,
};

#[tokio::test]
async fn a_login_is_locked_after_five_failed_attempts() {
    let f = fixture();
    f.sign_up("alice").await;

    for _ in 0..5 {
        let result = f.sign_in("alice", "guess").await;
        assert_eq!(result.unwrap_err(), AuthError::InvalidCredentials);
    }

    // Even the right password is refused while the login is locked.
    assert_eq!(f.sign_in("alice", PASSWORD).await.unwrap_err(), LOCKED);
    f.clock.advance(Duration::seconds(30));
    f.sign_in("alice", PASSWORD).await.unwrap();
    assert_eq!(f.store.failed_attempts("alice"), 0, "a success resets it");
}

#[tokio::test]
async fn unknown_logins_are_locked_too() {
    let f = fixture();

    for _ in 0..5 {
        f.sign_in("nobody", "guess").await.unwrap_err();
    }

    // The same answer as for a real account, so lockouts do not reveal which logins exist.
    assert_eq!(f.sign_in("nobody", "guess").await.unwrap_err(), LOCKED);
}

#[tokio::test]
async fn an_attempt_that_could_not_check_the_password_does_not_count() {
    let f = fixture();
    let (user, _) = f.signed_in_alice().await;

    f.hasher.set_busy(true);
    for login in ["alice", "nobody"] {
        for _ in 0..10 {
            assert_eq!(
                f.sign_in(login, PASSWORD).await.unwrap_err(),
                AuthError::Busy
            );
        }
        assert_eq!(f.store.failed_attempts(login), 0);
    }
    for _ in 0..10 {
        let result = f.change_password(&user, PASSWORD, NEW_PASSWORD).await;
        assert_eq!(result.unwrap_err(), AuthError::Busy);
    }
    f.hasher.set_busy(false);

    f.sign_in("alice", PASSWORD).await.unwrap();
}

#[tokio::test]
async fn implausible_input_is_refused_without_counting_or_hashing() {
    let f = fixture();

    for (login, password) in [
        ("", PASSWORD),
        ("not a login", PASSWORD),
        ("alice", ""),
        ("alice", &"x".repeat(129)),
    ] {
        let result = f.sign_in(login, password).await;
        assert_eq!(result.unwrap_err(), AuthError::InvalidCredentials);
    }

    assert_eq!(f.store.failed_attempts("alice"), 0);
    assert_eq!(f.hasher.dummy_checks(), 0);
}

#[tokio::test]
async fn a_blocked_account_cannot_sign_in() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    f.set_status(user.id, UserStatus::Blocked);

    let right_password = f.sign_in("alice", PASSWORD).await;
    let wrong_password = f.sign_in("alice", "guess").await;

    assert_eq!(right_password.unwrap_err(), AuthError::AccountBlocked);
    // Without the password, a blocked account looks like any other.
    assert_eq!(wrong_password.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(f.store.session_count(user.id), 0);
}

#[tokio::test]
async fn an_outdated_hash_is_replaced_at_sign_in() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    f.store.edit_account(user.id, |account| {
        account.password_hash = PasswordHash::new(format!("outdated:{PASSWORD}"));
    });

    let token = f.sign_in("alice", PASSWORD).await.unwrap();

    assert_eq!(f.password_hash("alice"), format!("fake:{PASSWORD}"));
    assert!(f.is_signed_in(&token).await);
}

/// A hasher that pauses after a check, like a real one that takes its time: `checked` fires once
/// the password has been checked, and the caller learns the result after `go_on`.
#[derive(Debug, Default)]
struct PausingHasher {
    inner: Arc<FakeHasher>,
    checked: Notify,
    go_on: Notify,
}

#[async_trait]
impl PasswordHasher for PausingHasher {
    async fn hash(&self, password: &Password) -> Result<PasswordHash, HashError> {
        self.inner.hash(password).await
    }

    async fn verify(
        &self,
        password: &Password,
        hash: &PasswordHash,
    ) -> Result<Verification, HashError> {
        let verification = self.inner.verify(password, hash).await;
        self.checked.notify_one();
        self.go_on.notified().await;
        verification
    }

    async fn verify_dummy(&self, password: &Password) -> Result<(), HashError> {
        self.inner.verify_dummy(password).await
    }
}

#[tokio::test]
async fn a_sign_in_that_overlaps_a_reset_gets_no_session() {
    let hasher = Arc::new(PausingHasher::default());
    let pausing = Arc::<PausingHasher>::clone(&hasher);
    let f = fixture_with(Arc::clone(&hasher.inner), pausing);
    let user = f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);

    // Someone who knows the old password signs in just before the owner resets it.
    let reset = async {
        hasher.checked.notified().await;
        f.reset_password(&link, RESET_PASSWORD).await.unwrap();
        hasher.go_on.notify_one();
    };
    let (signed_in, ()) = tokio::join!(f.sign_in("alice", PASSWORD), reset);

    assert_eq!(signed_in.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(f.store.session_count(user.id), 0);
}

// ---- sessions ----

#[tokio::test]
async fn malformed_or_unknown_tokens_do_not_authenticate() {
    let f = fixture();
    let unknown = SecretToken::generate().unwrap().encode();

    for token in ["", "garbage", unknown.as_str()] {
        assert_eq!(f.service.authenticate(token).await, Ok(None), "{token}");
    }
}

#[tokio::test]
async fn an_idle_session_ends_and_is_deleted() {
    let f = fixture();
    let (_, token) = f.signed_in_alice().await;

    f.clock.advance(Duration::minutes(10));

    assert!(!f.is_signed_in(&token).await);
    assert!(f.store.session(&token.hash()).is_none());
}

#[tokio::test]
async fn an_active_session_still_ends_at_the_absolute_timeout() {
    let f = fixture();
    let (_, token) = f.signed_in_alice().await;

    for _ in 0..6 {
        f.clock.advance(Duration::minutes(9));
        assert!(f.is_signed_in(&token).await);
    }
    f.clock.advance(Duration::minutes(6));

    assert!(!f.is_signed_in(&token).await);
}

#[tokio::test]
async fn using_a_session_moves_last_seen_at_most_once_a_minute() {
    let f = fixture();
    let (_, token) = f.signed_in_alice().await;
    let started = f.clock.now();
    let last_seen = || f.store.session(&token.hash()).unwrap().last_seen_at;

    f.clock.advance(Duration::seconds(30));
    assert!(f.is_signed_in(&token).await);
    assert_eq!(last_seen(), started);

    f.clock.advance(Duration::seconds(30));
    assert!(f.is_signed_in(&token).await);
    assert_eq!(last_seen(), started + Duration::minutes(1));
}

#[tokio::test]
async fn blocking_a_user_ends_their_sessions() {
    let f = fixture();
    let (user, token) = f.signed_in_alice().await;

    f.set_status(user.id, UserStatus::Blocked);

    assert!(!f.is_signed_in(&token).await);
    assert_eq!(f.store.session_count(user.id), 0);
}

#[tokio::test]
async fn sign_out_ends_only_that_session() {
    let f = fixture();
    let (_, first) = f.signed_in_alice().await;
    let second = f.sign_in("alice", PASSWORD).await.unwrap();

    f.service.sign_out(&first.encode()).await.unwrap();

    assert!(!f.is_signed_in(&first).await);
    assert!(f.is_signed_in(&second).await);
}

#[tokio::test]
async fn sign_out_everywhere_ends_all_sessions_of_the_user_only() {
    let f = fixture();
    let (alice, _) = f.signed_in_alice().await;
    f.sign_in("alice", PASSWORD).await.unwrap();
    let bob = f.sign_up("bob").await;
    f.sign_in("bob", PASSWORD).await.unwrap();

    f.service.sign_out_everywhere(alice.id).await.unwrap();

    assert_eq!(f.store.session_count(alice.id), 0);
    assert_eq!(f.store.session_count(bob.id), 1);
}

#[tokio::test]
async fn purge_deletes_what_has_expired() {
    let f = fixture();
    let (user, _) = f.signed_in_alice().await;
    f.sign_in("alice", "guess").await.unwrap_err();

    f.clock.advance(Duration::minutes(10));
    f.service.purge_expired().await.unwrap();
    assert_eq!(f.store.session_count(user.id), 0);
    assert_eq!(f.store.email_and_link_count(), (1, 1));
    assert_eq!(f.store.failed_attempts("alice"), 1);

    f.clock.advance(Duration::days(1));
    f.service.purge_expired().await.unwrap();
    assert_eq!(f.store.email_and_link_count(), (0, 0));
    assert_eq!(f.store.failed_attempts("alice"), 0);
}

// ---- password change ----

const NEW_PASSWORD: &str = "a brand new long passphrase";

#[tokio::test]
async fn changing_the_password_ends_other_sessions_and_starts_a_new_one() {
    let f = fixture();
    let (user, old_session) = f.signed_in_alice().await;

    let new_session = f
        .change_password(&user, PASSWORD, NEW_PASSWORD)
        .await
        .unwrap();

    assert!(!f.is_signed_in(&old_session).await);
    assert!(f.is_signed_in(&new_session).await);
    assert_eq!(f.store.session_count(user.id), 1);
    let old_password = f.sign_in("alice", PASSWORD).await;
    assert_eq!(old_password.unwrap_err(), AuthError::InvalidCredentials);
    f.sign_in("alice", NEW_PASSWORD).await.unwrap();
}

#[tokio::test]
async fn a_wrong_current_password_changes_nothing_and_counts_as_an_attempt() {
    let f = fixture();
    let (user, session) = f.signed_in_alice().await;

    let result = f.change_password(&user, "guess", NEW_PASSWORD).await;

    assert_eq!(result.unwrap_err(), AuthError::WrongCurrentPassword);
    assert_eq!(f.password_hash("alice"), format!("fake:{PASSWORD}"));
    assert!(f.is_signed_in(&session).await);
    assert_eq!(f.store.failed_attempts("alice"), 1);
}

#[tokio::test]
async fn a_weak_new_password_is_rejected() {
    let f = fixture();
    let (user, _) = f.signed_in_alice().await;

    let result = f.change_password(&user, PASSWORD, "short").await;

    assert!(
        matches!(result, Err(AuthError::InvalidInput(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_password_change_cancels_reset_links() {
    let f = fixture();
    let (user, _) = f.signed_in_alice().await;
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);

    f.change_password(&user, PASSWORD, NEW_PASSWORD)
        .await
        .unwrap();

    let reset = f.reset_password(&link, RESET_PASSWORD).await;
    assert_eq!(reset, Err(AuthError::InvalidLink));
    assert_eq!(f.password_hash("alice"), format!("fake:{NEW_PASSWORD}"));
}

// ---- email verification ----

#[tokio::test]
async fn sign_up_emails_a_verification_link() {
    let f = fixture();

    let user = f.sign_up("alice").await;

    assert!(!user.email_verified);
    let sent = f.mailer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "alice@example.com");
    assert_eq!(sent[0].purpose, LinkPurpose::VerifyEmail);
    assert_eq!(sent[0].token.len(), 43);
}

#[tokio::test]
async fn the_verification_link_verifies_the_email_once() {
    let f = fixture();
    f.sign_up("alice").await;
    let link = f.emailed_token("alice", LinkPurpose::VerifyEmail);

    f.service.verify_email(&link).await.unwrap();

    assert!(f.store.account("alice").unwrap().user.email_verified);
    let again = f.service.verify_email(&link).await;
    assert_eq!(again, Err(AuthError::InvalidLink));
}

#[tokio::test]
async fn an_expired_verification_link_is_refused() {
    let f = fixture();
    f.sign_up("alice").await;
    let link = f.emailed_token("alice", LinkPurpose::VerifyEmail);

    f.clock.advance(Duration::hours(24));

    let result = f.service.verify_email(&link).await;
    assert_eq!(result, Err(AuthError::InvalidLink));
    assert!(!f.store.account("alice").unwrap().user.email_verified);
}

#[tokio::test]
async fn a_link_for_a_previous_address_does_nothing() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let verify = f.emailed_token("alice", LinkPurpose::VerifyEmail);
    let reset = f.emailed_token("alice", LinkPurpose::ResetPassword);
    f.store.edit_account(user.id, |account| {
        account.user.email = Email::parse("alice@new.example").unwrap();
    });

    let verified = f.service.verify_email(&verify).await;
    let was_reset = f.reset_password(&reset, RESET_PASSWORD).await;

    assert_eq!(verified, Err(AuthError::InvalidLink));
    assert_eq!(was_reset, Err(AuthError::InvalidLink));
    let account = f.store.account("alice").unwrap();
    assert!(!account.user.email_verified);
}

#[tokio::test]
async fn malformed_unknown_and_foreign_tokens_are_invalid_links() {
    let f = fixture();
    f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let reset = f.emailed_token("alice", LinkPurpose::ResetPassword);
    let unknown = SecretToken::generate().unwrap().encode();

    for token in ["", "not a token", unknown.as_str(), reset.as_str()] {
        let result = f.service.verify_email(token).await;
        assert_eq!(result, Err(AuthError::InvalidLink), "{token}");
    }
}

#[tokio::test]
async fn verification_emails_are_limited_and_stop_once_verified() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    let first = f.emailed_token("alice", LinkPurpose::VerifyEmail);

    assert_eq!(
        f.service.send_verification_email(&user).await,
        Err(AuthError::TooManyAttempts {
            retry_after_secs: 60
        })
    );
    f.clock.advance(Duration::minutes(1));
    f.service.send_verification_email(&user).await.unwrap();
    f.deliver_emails().await;
    assert_eq!(f.emails_sent(LinkPurpose::VerifyEmail), 2);

    // Either link works.
    f.service.verify_email(&first).await.unwrap();
    let verified = f.store.account("alice").unwrap().user;
    assert_eq!(
        f.service.send_verification_email(&verified).await,
        Err(AuthError::EmailAlreadyVerified)
    );
}

// ---- password reset ----

const RESET_PASSWORD: &str = "a fresh password after a reset";

#[tokio::test]
async fn a_reset_is_emailed_only_for_an_active_account() {
    let f = fixture();
    f.sign_up("alice").await;
    let bob = f.sign_up("bob").await;
    f.set_status(bob.id, UserStatus::Blocked);

    for email in [
        " Alice@Example.com",
        "nobody@example.com",
        "bob@example.com",
    ] {
        f.request_reset(email).await;
    }

    assert_eq!(f.emails_sent(LinkPurpose::ResetPassword), 1);
    let to_alice = f
        .mailer
        .last("alice@example.com", LinkPurpose::ResetPassword);
    assert!(to_alice.is_some());
}

#[tokio::test]
async fn reset_emails_are_limited_without_saying_so() {
    let f = fixture();
    f.sign_up("alice").await;

    f.request_reset("alice@example.com").await;
    f.request_reset("alice@example.com").await;

    assert_eq!(f.emails_sent(LinkPurpose::ResetPassword), 1);
}

#[tokio::test]
async fn changing_the_password_does_not_free_the_email_limit() {
    let f = fixture();
    // The address is not verified, so it may be someone else's.
    let user = f.sign_up("mallory").await;
    let mut current = PASSWORD.to_string();

    for round in 0..5 {
        f.request_reset("mallory@example.com").await;
        let next = format!("another long passphrase {round}");
        f.change_password(&user, &current, &next).await.unwrap();
        current = next;
    }

    assert_eq!(f.emails_sent(LinkPurpose::ResetPassword), 1);
}

#[tokio::test]
async fn someone_asking_for_resets_cannot_keep_the_owner_from_one() {
    let f = fixture();
    f.sign_up("alice").await;

    // A stranger asks for alice's reset every minute for three hours.
    for _ in 0..180 {
        f.request_reset("alice@example.com").await;
        f.clock.advance(Duration::minutes(1));
    }

    // Whatever the limit let through, a link in her mailbox still works.
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);
    f.reset_password(&link, RESET_PASSWORD).await.unwrap();
    assert!(f.emails_sent(LinkPurpose::ResetPassword) <= 9);
}

#[tokio::test]
async fn a_reset_sets_the_password_ends_sessions_and_verifies_the_email() {
    let f = fixture();
    let (user, session) = f.signed_in_alice().await;
    for _ in 0..5 {
        f.sign_in("alice", "wrong guess").await.unwrap_err();
    }
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);

    f.reset_password(&link, RESET_PASSWORD).await.unwrap();

    assert_eq!(f.store.session_count(user.id), 0);
    assert!(!f.is_signed_in(&session).await);
    assert!(f.store.account("alice").unwrap().user.email_verified);
    // The link worked once, and the new password signs in although the login was locked.
    let again = f.reset_password(&link, "one more long passphrase").await;
    assert_eq!(again, Err(AuthError::InvalidLink));
    f.sign_in("alice", RESET_PASSWORD).await.unwrap();
}

#[tokio::test]
async fn a_failed_reset_leaves_the_link_working() {
    let f = fixture();
    f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);

    let weak = f.reset_password(&link, "short").await;
    f.hasher.set_busy(true);
    let busy = f.reset_password(&link, RESET_PASSWORD).await;
    f.hasher.set_busy(false);

    assert!(matches!(weak, Err(AuthError::InvalidInput(_))), "{weak:?}");
    assert_eq!(busy, Err(AuthError::Busy));
    f.reset_password(&link, RESET_PASSWORD).await.unwrap();
    assert_eq!(f.password_hash("alice"), format!("fake:{RESET_PASSWORD}"));
}

#[tokio::test]
async fn a_reset_link_expires_after_an_hour() {
    let f = fixture();
    f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);

    f.clock.advance(Duration::hours(1));

    let result = f.reset_password(&link, RESET_PASSWORD).await;
    assert_eq!(result, Err(AuthError::InvalidLink));
    assert_eq!(f.password_hash("alice"), format!("fake:{PASSWORD}"));
}

#[tokio::test]
async fn a_blocked_account_cannot_be_reset() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    f.request_reset("alice@example.com").await;
    let link = f.emailed_token("alice", LinkPurpose::ResetPassword);
    f.set_status(user.id, UserStatus::Blocked);

    let result = f.reset_password(&link, RESET_PASSWORD).await;

    assert_eq!(result, Err(AuthError::AccountBlocked));
    assert_eq!(f.password_hash("alice"), format!("fake:{PASSWORD}"));
}

// ---- sending email ----

fn unavailable() -> MailError {
    MailError::Unavailable("connection refused".to_string())
}

#[tokio::test]
async fn an_email_is_sent_once_the_mail_server_is_back() {
    let f = fixture();
    f.mailer.fail_with(Some(unavailable()));
    f.sign_up("alice").await;
    assert!(f.mailer.sent().is_empty());

    f.mailer.fail_with(None);
    f.deliver_emails().await;
    assert!(f.mailer.sent().is_empty(), "the next attempt is not due");
    f.clock.advance(Duration::minutes(1));
    f.deliver_emails().await;

    let link = f.emailed_token("alice", LinkPurpose::VerifyEmail);
    f.service.verify_email(&link).await.unwrap();
}

#[tokio::test]
async fn an_email_that_never_went_out_can_be_asked_for_again() {
    let f = fixture();
    let user = f.sign_up("alice").await;
    f.clock.advance(Duration::minutes(1));

    let rejected = MailError::Rejected("no such mailbox".to_string());
    f.mailer.fail_with(Some(rejected));
    f.service.send_verification_email(&user).await.unwrap();
    f.deliver_emails().await;
    f.mailer.fail_with(None);

    // At once: the one that failed does not count.
    f.service.send_verification_email(&user).await.unwrap();
    f.deliver_emails().await;
    assert_eq!(f.emails_sent(LinkPurpose::VerifyEmail), 2);
}

#[tokio::test]
async fn an_email_is_given_up_after_half_an_hour_of_attempts() {
    let f = fixture();
    f.mailer.fail_with(Some(unavailable()));
    f.sign_up("alice").await;

    // Attempts at 0, 1, 3, 7, 15 and 31 minutes.
    for _ in 0..31 {
        f.clock.advance(Duration::minutes(1));
        f.deliver_emails().await;
    }
    f.mailer.fail_with(None);
    f.clock.advance(Duration::hours(1));
    f.deliver_emails().await;

    assert!(f.mailer.sent().is_empty());
}

#[tokio::test]
async fn a_storage_failure_is_reported() {
    let f = fixture();
    f.store.break_down("connection refused");

    let result = f.sign_in("alice", PASSWORD).await;

    assert_eq!(
        result.unwrap_err(),
        AuthError::Store(StoreError::Unavailable("connection refused".to_string()))
    );
}
