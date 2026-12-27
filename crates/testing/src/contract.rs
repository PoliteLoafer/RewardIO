//! The contract of the auth storage, as tests that take any implementation.
//!
//! [`store_contract!`](crate::store_contract) lists them all, so a new test here runs against every
//! implementation at once. Each expects a store with nothing in it.

#![expect(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    reason = "these are tests: a panic is how they fail"
)]

use rewardio_core::StoreError;
use rewardio_core::auth::{
    Account, Admission, AuthStore, Delivery, DeliveryPolicy, DisplayName, DueEmail, Email,
    EmailLimits, LinkPurpose, LockoutPolicy, Login, NewAccount, PasswordChange, PasswordHash,
    PasswordVersion, Session, TokenHash, User, UserRole, UserStatus,
};
use time::{Duration, OffsetDateTime};

/// Calls `$test!(name)` for every contract test. An implementation defines `$test` to run
/// `contract::name` on a fresh store.
#[macro_export]
macro_rules! store_contract {
    ($test:ident) => {
        $test!(an_account_is_created_active_and_unverified);
        $test!(a_taken_login_or_email_is_a_conflict_and_changes_nothing);
        $test!(a_hash_is_upgraded_only_if_unchanged);
        $test!(a_password_change_replaces_every_session);
        $test!(a_password_change_cancels_resets);
        $test!(a_stale_password_change_changes_nothing);
        $test!(a_session_does_not_open_on_an_old_password);
        $test!(a_reset_takes_the_account_back);
        $test!(a_reset_link_works_once_even_for_concurrent_requests);
        $test!(links_work_only_for_their_purpose_and_time);
        $test!(verifying_uses_up_every_verification_link);
        $test!(sessions_are_found_touched_and_ended);
        $test!(expired_and_idle_sessions_are_deleted);
        $test!(concurrent_attempts_are_each_counted);
        $test!(a_lock_ends_and_a_reset_forgets_the_attempts);
        $test!(a_withdrawn_attempt_does_not_count);
        $test!(an_attempt_and_a_reset_do_not_disturb_each_other);
        $test!(stale_attempts_are_deleted);
        $test!(concurrent_requests_cannot_pass_the_email_limit);
        $test!(an_email_given_up_does_not_count_toward_the_limit);
        $test!(a_cancelled_email_still_counts_toward_the_limit);
        $test!(an_email_is_claimed_once_and_again_after_the_retry_delay);
        $test!(an_email_is_given_up_after_the_last_attempt);
        $test!(old_emails_and_expired_links_are_deleted);
    };
}

/// PostgreSQL keeps microseconds, so the time is a whole second to compare exactly.
const NOW: OffsetDateTime = time::macros::datetime!(2030-01-01 12:00 UTC);
const DELIVERY: DeliveryPolicy = DeliveryPolicy::DEFAULT;
const NO_INTERVAL: EmailLimits = EmailLimits {
    min_interval: Duration::ZERO,
    verify_email: 5,
    reset_password: 3,
};

fn hash(text: &str) -> PasswordHash {
    PasswordHash::new(text.to_string())
}

fn login(text: &str) -> Login {
    Login::parse(text).unwrap()
}

fn new_account(login: &str) -> NewAccount {
    NewAccount {
        login: Login::parse(login).unwrap(),
        name: DisplayName::parse("Test User").unwrap(),
        email: Email::parse(&format!("{login}@example.com")).unwrap(),
        role: UserRole::User,
        password_hash: hash("hash-1"),
    }
}

/// An account whose verification email has already gone out.
async fn alice(store: &impl AuthStore) -> User {
    let user = store
        .create_account(&new_account("alice"), NOW)
        .await
        .unwrap();
    let email = claim(store, 200, NOW).await.unwrap();
    store.finish_email(email.id, Delivery::Sent).await.unwrap();
    user
}

async fn account(store: &impl AuthStore, user: &User) -> Account {
    store.find_account(user.id).await.unwrap().unwrap()
}

/// A token hash of one repeated byte: each number is another token.
fn token(byte: u8) -> TokenHash {
    TokenHash([byte; 32])
}

fn session(user: &User, byte: u8, start: OffsetDateTime) -> Session {
    Session {
        token_hash: token(byte),
        user_id: user.id,
        created_at: start,
        last_seen_at: start,
        expires_at: start + Duration::hours(12),
    }
}

async fn open(store: &impl AuthStore, session: &Session, version: i32) -> bool {
    store
        .open_session(session, PasswordVersion(version))
        .await
        .unwrap()
}

async fn has_session(store: &impl AuthStore, byte: u8) -> bool {
    store.find_session(&token(byte)).await.unwrap().is_some()
}

async fn claim(store: &impl AuthStore, byte: u8, now: OffsetDateTime) -> Option<DueEmail> {
    store
        .claim_email(&token(byte), now, &DELIVERY)
        .await
        .unwrap()
}

async fn queue(
    store: &impl AuthStore,
    user: &User,
    purpose: LinkPurpose,
    now: OffsetDateTime,
) -> Admission {
    store
        .queue_email(user.id, purpose, now, &NO_INTERVAL)
        .await
        .unwrap()
}

/// Queues an email and sends it with the link `byte`.
async fn send_link(store: &impl AuthStore, user: &User, purpose: LinkPurpose, byte: u8) {
    assert_eq!(queue(store, user, purpose, NOW).await, Admission::Allowed);
    let email = claim(store, byte, NOW).await.unwrap();
    store.finish_email(email.id, Delivery::Sent).await.unwrap();
}

async fn link_works(store: &impl AuthStore, byte: u8, purpose: LinkPurpose) -> bool {
    let user = store.find_link_user(&token(byte), purpose, NOW).await;
    user.unwrap().is_some()
}

// ---- accounts and passwords ----

pub async fn an_account_is_created_active_and_unverified(store: &impl AuthStore) {
    let user = store
        .create_account(&new_account("alice"), NOW)
        .await
        .unwrap();

    assert_eq!(user.login.as_str(), "alice");
    assert_eq!(user.name.as_str(), "Test User");
    assert_eq!(user.email.as_str(), "alice@example.com");
    assert!(!user.email_verified);
    assert_eq!(user.role, UserRole::User);
    assert_eq!(user.status, UserStatus::Active);

    let stored = store.find_account(user.id).await.unwrap().unwrap();
    assert_eq!(stored.user, user);
    assert_eq!(stored.password_hash, hash("hash-1"));
    assert_eq!(stored.password_version, PasswordVersion(1));
    let by_login = store.find_account_by_login(&user.login).await.unwrap();
    assert_eq!(by_login, Some(stored));
    let by_email = store.find_user_by_email(&user.email).await.unwrap();
    assert_eq!(by_email, Some(user.clone()));
    let unknown = store.find_account_by_login(&login("nobody")).await.unwrap();
    assert_eq!(unknown, None);

    let email = claim(store, 1, NOW).await.unwrap();
    assert_eq!(email.user_id, user.id);
    assert_eq!(email.to, user.email);
    assert_eq!(email.purpose, LinkPurpose::VerifyEmail);
}

pub async fn a_taken_login_or_email_is_a_conflict_and_changes_nothing(store: &impl AuthStore) {
    let user = alice(store).await;
    let mut same_login = new_account("alice");
    same_login.email = Email::parse("other@example.com").unwrap();
    same_login.password_hash = hash("attacker");
    let mut same_email = new_account("mallory");
    same_email.email = user.email.clone();

    for taken in [same_login, same_email] {
        let result = store.create_account(&taken, NOW).await;
        assert!(matches!(result, Err(StoreError::Conflict(_))), "{result:?}");
    }

    assert_eq!(account(store, &user).await.password_hash, hash("hash-1"));
    assert_eq!(claim(store, 1, NOW).await, None, "no email is queued");
}

pub async fn a_hash_is_upgraded_only_if_unchanged(store: &impl AuthStore) {
    let user = alice(store).await;

    store
        .upgrade_password_hash(user.id, &hash("hash-1"), &hash("hash-2"))
        .await
        .unwrap();
    store
        .upgrade_password_hash(user.id, &hash("hash-1"), &hash("hash-3"))
        .await
        .unwrap();

    let stored = account(store, &user).await;
    assert_eq!(stored.password_hash, hash("hash-2"));
    // The password is the same one, so sign-ins under way are not turned away.
    assert_eq!(stored.password_version, PasswordVersion(1));
}

async fn change_password(store: &impl AuthStore, user: &User, version: i32, byte: u8) -> bool {
    store
        .change_password(PasswordChange {
            current_version: PasswordVersion(version),
            new_hash: &hash("hash-2"),
            session: &session(user, byte, NOW),
        })
        .await
        .unwrap()
}

pub async fn a_password_change_replaces_every_session(store: &impl AuthStore) {
    let user = alice(store).await;
    let bob = store
        .create_account(&new_account("bob"), NOW)
        .await
        .unwrap();
    assert!(open(store, &session(&user, 1, NOW), 1).await);
    assert!(open(store, &session(&user, 2, NOW), 1).await);
    assert!(open(store, &session(&bob, 3, NOW), 1).await);

    assert!(change_password(store, &user, 1, 4).await);

    let stored = account(store, &user).await;
    assert_eq!(stored.password_hash, hash("hash-2"));
    assert_eq!(stored.password_version, PasswordVersion(2));
    assert!(!has_session(store, 1).await);
    assert!(!has_session(store, 2).await);
    assert!(has_session(store, 3).await, "another user stays signed in");
    assert!(has_session(store, 4).await, "the new session is there");
}

pub async fn a_password_change_cancels_resets(store: &impl AuthStore) {
    let user = alice(store).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 1).await;
    send_link(store, &user, LinkPurpose::VerifyEmail, 2).await;
    queue(store, &user, LinkPurpose::ResetPassword, NOW).await;

    assert!(change_password(store, &user, 1, 3).await);

    assert!(!link_works(store, 1, LinkPurpose::ResetPassword).await);
    assert!(link_works(store, 2, LinkPurpose::VerifyEmail).await);
    assert_eq!(claim(store, 4, NOW).await, None, "the queued reset is gone");
}

pub async fn a_stale_password_change_changes_nothing(store: &impl AuthStore) {
    let user = alice(store).await;
    assert!(change_password(store, &user, 1, 1).await);

    assert!(!change_password(store, &user, 1, 2).await);

    assert_eq!(
        account(store, &user).await.password_version,
        PasswordVersion(2)
    );
    assert!(has_session(store, 1).await);
    assert!(!has_session(store, 2).await);
}

pub async fn a_session_does_not_open_on_an_old_password(store: &impl AuthStore) {
    let user = alice(store).await;
    assert!(change_password(store, &user, 1, 1).await);

    assert!(!open(store, &session(&user, 2, NOW), 1).await);
    assert!(!has_session(store, 2).await);
    assert!(open(store, &session(&user, 3, NOW), 2).await);
}

pub async fn a_reset_takes_the_account_back(store: &impl AuthStore) {
    let user = alice(store).await;
    assert!(open(store, &session(&user, 1, NOW), 1).await);
    send_link(store, &user, LinkPurpose::ResetPassword, 2).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 3).await;
    send_link(store, &user, LinkPurpose::VerifyEmail, 4).await;
    let policy = LockoutPolicy {
        free_attempts: 1,
        ..LockoutPolicy::DEFAULT
    };
    store
        .admit_attempt(&user.login, NOW, &policy)
        .await
        .unwrap();

    let reset = store.reset_password(&token(2), &hash("hash-2"), NOW).await;

    assert!(reset.unwrap());
    let stored = account(store, &user).await;
    assert_eq!(stored.password_hash, hash("hash-2"));
    assert_eq!(stored.password_version, PasswordVersion(2));
    assert!(stored.user.email_verified);
    assert!(!has_session(store, 1).await);
    assert!(!link_works(store, 3, LinkPurpose::ResetPassword).await);
    assert!(!link_works(store, 4, LinkPurpose::VerifyEmail).await);
    let attempt = store.admit_attempt(&user.login, NOW, &policy).await;
    assert_eq!(attempt.unwrap(), Admission::Allowed, "the lock is gone");
}

pub async fn a_reset_link_works_once_even_for_concurrent_requests(store: &impl AuthStore) {
    let user = alice(store).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 1).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 2).await;

    // Two requests with one link, and one with another link of the same user.
    let (link, other_link) = (token(1), token(2));
    let (first, second) = (hash("first"), hash("second"));
    let resets = <[_; 3]>::from(tokio::join!(
        store.reset_password(&link, &first, NOW),
        store.reset_password(&link, &second, NOW),
        store.reset_password(&other_link, &second, NOW),
    ));

    let succeeded = resets.iter().filter(|reset| **reset == Ok(true)).count();
    let refused = resets.iter().filter(|reset| **reset == Ok(false)).count();
    assert_eq!((succeeded, refused), (1, 2), "{resets:?}");
    assert_eq!(
        account(store, &user).await.password_version,
        PasswordVersion(2)
    );
}

pub async fn links_work_only_for_their_purpose_and_time(store: &impl AuthStore) {
    let user = alice(store).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 1).await;
    let hour_later = NOW + Duration::hours(1);

    let found = store
        .find_link_user(&token(1), LinkPurpose::ResetPassword, NOW)
        .await;
    assert_eq!(found.unwrap(), Some(user.clone()));
    assert!(!link_works(store, 1, LinkPurpose::VerifyEmail).await);
    assert_eq!(store.verify_email(&token(1), NOW).await.unwrap(), None);
    assert!(!link_works(store, 9, LinkPurpose::ResetPassword).await);

    let expired = store
        .find_link_user(&token(1), LinkPurpose::ResetPassword, hour_later)
        .await;
    assert_eq!(expired.unwrap(), None);
    let reset = store
        .reset_password(&token(1), &hash("hash-2"), hour_later)
        .await;
    assert_eq!(reset, Ok(false));
    assert_eq!(account(store, &user).await.password_hash, hash("hash-1"));
}

pub async fn verifying_uses_up_every_verification_link(store: &impl AuthStore) {
    let user = alice(store).await;
    send_link(store, &user, LinkPurpose::VerifyEmail, 1).await;
    send_link(store, &user, LinkPurpose::VerifyEmail, 2).await;
    send_link(store, &user, LinkPurpose::ResetPassword, 3).await;
    queue(store, &user, LinkPurpose::VerifyEmail, NOW).await;

    let verified = store.verify_email(&token(1), NOW).await.unwrap();

    assert_eq!(verified, Some(user.id));
    assert!(account(store, &user).await.user.email_verified);
    assert_eq!(store.verify_email(&token(1), NOW).await.unwrap(), None);
    assert!(!link_works(store, 2, LinkPurpose::VerifyEmail).await);
    assert!(link_works(store, 3, LinkPurpose::ResetPassword).await);
    assert_eq!(claim(store, 4, NOW).await, None);
}

// ---- sessions ----

pub async fn sessions_are_found_touched_and_ended(store: &impl AuthStore) {
    let user = alice(store).await;
    let first = session(&user, 1, NOW);
    assert!(open(store, &first, 1).await);
    assert!(open(store, &session(&user, 2, NOW), 1).await);

    let found = store.find_session(&token(1)).await.unwrap();
    assert_eq!(found, Some((first, user.clone())));

    let later = NOW + Duration::minutes(5);
    store.touch_session(&token(1), later).await.unwrap();
    let (touched, _) = store.find_session(&token(1)).await.unwrap().unwrap();
    assert_eq!(touched.last_seen_at, later);
    assert_eq!(touched.created_at, NOW);

    store.end_session(&token(1)).await.unwrap();
    store.end_session(&token(9)).await.unwrap();
    assert!(!has_session(store, 1).await);
    assert!(has_session(store, 2).await);
    store.end_sessions_of(user.id).await.unwrap();
    assert!(!has_session(store, 2).await);
}

pub async fn expired_and_idle_sessions_are_deleted(store: &impl AuthStore) {
    let user = alice(store).await;
    let now = NOW + Duration::hours(12);
    let mut live = session(&user, 1, NOW + Duration::hours(1));
    live.last_seen_at = now;
    let mut expired = session(&user, 2, NOW);
    expired.last_seen_at = now;
    let idle = session(&user, 3, NOW + Duration::hours(1));
    for session in [&live, &expired, &idle] {
        assert!(open(store, session, 1).await);
    }

    let deleted = store.delete_expired_sessions(now, now - Duration::minutes(30));

    assert_eq!(deleted.await.unwrap(), 2);
    assert!(has_session(store, 1).await);
}

// ---- sign-in attempts ----

pub async fn concurrent_attempts_are_each_counted(store: &impl AuthStore) {
    let login = login("alice");
    let policy = LockoutPolicy::DEFAULT;
    let attempt = || store.admit_attempt(&login, NOW, &policy);

    let attempts = <[_; 6]>::from(tokio::join!(
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt(),
        attempt()
    ));

    let admitted = attempts
        .into_iter()
        .filter(|admission| *admission == Ok(Admission::Allowed))
        .count();
    assert_eq!(admitted, 5);
}

pub async fn a_lock_ends_and_a_reset_forgets_the_attempts(store: &impl AuthStore) {
    let login = login("alice");
    let policy = LockoutPolicy {
        free_attempts: 1,
        ..LockoutPolicy::DEFAULT
    };
    let until = NOW + Duration::seconds(30);
    let admit = |now| store.admit_attempt(&login, now, &policy);

    assert_eq!(admit(NOW).await, Ok(Admission::Allowed));
    assert_eq!(admit(NOW).await, Ok(Admission::Locked { until }));
    assert_eq!(admit(until).await, Ok(Admission::Allowed));
    // The second failure in a row locks for twice as long.
    assert_eq!(
        admit(until).await,
        Ok(Admission::Locked {
            until: until + Duration::minutes(1)
        })
    );

    store.reset_attempts(&login).await.unwrap();
    assert_eq!(admit(until).await, Ok(Admission::Allowed));
}

pub async fn a_withdrawn_attempt_does_not_count(store: &impl AuthStore) {
    let login = login("alice");
    let policy = LockoutPolicy {
        free_attempts: 1,
        ..LockoutPolicy::DEFAULT
    };

    for _ in 0..3 {
        let admission = store.admit_attempt(&login, NOW, &policy).await;
        assert_eq!(admission, Ok(Admission::Allowed));
        store.withdraw_attempt(&login).await.unwrap();
    }
    store.withdraw_attempt(&login).await.unwrap();
}

pub async fn an_attempt_and_a_reset_do_not_disturb_each_other(store: &impl AuthStore) {
    let login = login("alice");
    let policy = LockoutPolicy {
        free_attempts: u32::MAX,
        ..LockoutPolicy::DEFAULT
    };

    for _ in 0..100 {
        store.admit_attempt(&login, NOW, &policy).await.unwrap();
        let (admission, reset) = tokio::join!(
            store.admit_attempt(&login, NOW, &policy),
            store.reset_attempts(&login),
        );
        assert_eq!(admission, Ok(Admission::Allowed));
        reset.unwrap();
    }
}

pub async fn stale_attempts_are_deleted(store: &impl AuthStore) {
    let policy = LockoutPolicy::DEFAULT;
    let day_ago = NOW - Duration::days(1);
    for (login, at) in [
        (login("old"), day_ago - Duration::seconds(1)),
        (login("recent"), day_ago),
    ] {
        store.admit_attempt(&login, at, &policy).await.unwrap();
    }

    assert_eq!(store.delete_stale_attempts(day_ago).await, Ok(1));
}

// ---- emails ----

pub async fn concurrent_requests_cannot_pass_the_email_limit(store: &impl AuthStore) {
    let user = alice(store).await;
    let request = || queue(store, &user, LinkPurpose::ResetPassword, NOW);

    let admissions = <[_; 5]>::from(tokio::join!(
        request(),
        request(),
        request(),
        request(),
        request()
    ));

    let refused = Admission::Locked {
        until: NOW + Duration::hours(1),
    };
    let count = |wanted| admissions.iter().filter(|a| **a == wanted).count();
    assert_eq!(count(Admission::Allowed), 3, "{admissions:?}");
    assert_eq!(count(refused), 2, "{admissions:?}");
    // The other purpose has a limit of its own.
    assert_eq!(
        queue(store, &user, LinkPurpose::VerifyEmail, NOW).await,
        Admission::Allowed
    );
}

const ONE_RESET: EmailLimits = EmailLimits {
    reset_password: 1,
    ..NO_INTERVAL
};

async fn queue_one_reset(store: &impl AuthStore, user: &User) -> Admission {
    store
        .queue_email(user.id, LinkPurpose::ResetPassword, NOW, &ONE_RESET)
        .await
        .unwrap()
}

pub async fn an_email_given_up_does_not_count_toward_the_limit(store: &impl AuthStore) {
    let user = alice(store).await;
    assert_eq!(queue_one_reset(store, &user).await, Admission::Allowed);
    let email = claim(store, 1, NOW).await.unwrap();
    assert_ne!(queue_one_reset(store, &user).await, Admission::Allowed);

    store
        .finish_email(email.id, Delivery::Failed)
        .await
        .unwrap();

    assert_eq!(queue_one_reset(store, &user).await, Admission::Allowed);
}

pub async fn a_cancelled_email_still_counts_toward_the_limit(store: &impl AuthStore) {
    let user = alice(store).await;
    assert_eq!(queue_one_reset(store, &user).await, Admission::Allowed);
    // Being sent just now: the password change cannot call it back.
    let email = claim(store, 1, NOW).await.unwrap();

    assert!(change_password(store, &user, 1, 2).await);

    assert_ne!(queue_one_reset(store, &user).await, Admission::Allowed);
    // Not even a failure reported afterwards gives the email back.
    store
        .finish_email(email.id, Delivery::Failed)
        .await
        .unwrap();
    assert_ne!(queue_one_reset(store, &user).await, Admission::Allowed);
}

pub async fn an_email_is_claimed_once_and_again_after_the_retry_delay(store: &impl AuthStore) {
    let user = alice(store).await;
    queue(store, &user, LinkPurpose::ResetPassword, NOW).await;

    let (first, second) = tokio::join!(claim(store, 1, NOW), claim(store, 2, NOW));
    let (claimed, link) = match (first, second) {
        (Some(email), None) => (email, 1),
        (None, Some(email)) => (email, 2),
        other => panic!("claimed by both or neither: {other:?}"),
    };
    assert_eq!(claimed.attempt, 1);
    assert!(link_works(store, link, LinkPurpose::ResetPassword).await);
    assert!(!link_works(store, 3 - link, LinkPurpose::ResetPassword).await);

    let retry = NOW + DELIVERY.retry_after(1);
    assert_eq!(claim(store, 3, retry - Duration::SECOND).await, None);
    let again = claim(store, 4, retry).await.unwrap();
    assert_eq!(again.id, claimed.id);
    assert_eq!(again.attempt, 2);
    // The first attempt may have gone through after all, so its link works too.
    assert!(link_works(store, link, LinkPurpose::ResetPassword).await);
    assert!(link_works(store, 4, LinkPurpose::ResetPassword).await);

    store.finish_email(again.id, Delivery::Sent).await.unwrap();
    assert_eq!(claim(store, 5, retry + Duration::hours(1)).await, None);
}

pub async fn an_email_is_given_up_after_the_last_attempt(store: &impl AuthStore) {
    store
        .create_account(&new_account("alice"), NOW)
        .await
        .unwrap();
    let two_attempts = DeliveryPolicy {
        max_attempts: 2,
        ..DELIVERY
    };
    let mut attempts = 0;

    for hour in 0..4_u8 {
        let now = NOW + Duration::hours(i64::from(hour));
        let claimed = store.claim_email(&token(hour), now, &two_attempts).await;
        attempts += u32::from(claimed.unwrap().is_some());
    }

    assert_eq!(attempts, 2);
}

pub async fn old_emails_and_expired_links_are_deleted(store: &impl AuthStore) {
    // Its verification email was requested, and its link sent, at `NOW`.
    let user = alice(store).await;
    let later = NOW + Duration::hours(23);
    queue(store, &user, LinkPurpose::ResetPassword, later).await;
    claim(store, 1, later).await.unwrap();

    let day_later = NOW + Duration::hours(24);
    let deleted = store.delete_old_emails(NOW + Duration::SECOND, day_later - Duration::SECOND);
    assert_eq!(deleted.await, Ok(1), "the old email; its link still works");
    let deleted = store.delete_old_emails(NOW + Duration::SECOND, day_later);
    assert_eq!(deleted.await, Ok(2), "both links have expired");
}
