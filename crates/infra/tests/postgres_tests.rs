//! The PostgreSQL repositories against a real database. Each test is skipped unless
//! `REWARDIO_TEST_DATABASE_URL` is set (CI sets it). The database is migrated first, and every
//! test uses logins of its own, so the tests can share one database and run in parallel.

use rewardio_core::{
    Admission, EmailLink, EmailLinkPolicy, EmailLinkRepository, LinkPurpose, LockoutPolicy,
    LoginAttemptRepository, NewUser, PasswordHash, RepositoryError, SecretToken, Session,
    SessionRepository, TokenHash, User, UserId, UserRepository, UserRole, UserStatus,
};
use rewardio_infra::{
    PostgresEmailLinkRepository, PostgresLoginAttemptRepository, PostgresSessionRepository,
    PostgresUserRepository,
};
use sqlx::PgPool;
use sqlx::migrate::Migrator;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use time::{Duration, OffsetDateTime};

static MIGRATOR: Migrator = sqlx::migrate!("../api/migrations");

#[expect(
    clippy::print_stdout,
    reason = "says why a test passed without running"
)]
async fn database() -> Option<Arc<PgPool>> {
    let Ok(url) = std::env::var("REWARDIO_TEST_DATABASE_URL") else {
        println!("skipped: REWARDIO_TEST_DATABASE_URL is not set");
        return None;
    };
    let pool = PgPool::connect(&url)
        .await
        .expect("REWARDIO_TEST_DATABASE_URL is reachable");
    MIGRATOR.run(&pool).await.expect("migrations apply");
    Some(Arc::new(pool))
}

/// A login no other test (or earlier run) uses.
fn unique(prefix: &str) -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = OffsetDateTime::now_utc().unix_timestamp_nanos();
    format!("{prefix}{nanos}-{}", COUNTER.fetch_add(1, Ordering::SeqCst))
}

/// PostgreSQL keeps microseconds, so test times are whole seconds to compare exactly.
fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("0 is a valid nanosecond")
}

fn new_user(login: &str) -> NewUser {
    NewUser {
        login: login.to_string(),
        name: "Test User".to_string(),
        email: format!("{login}@example.com"),
        role: UserRole::User,
        password_hash: PasswordHash::new("hash-1".to_string()),
    }
}

#[tokio::test]
async fn users_are_created_and_found() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);
    let login = unique("create");

    let created = users.create(new_user(&login)).await.unwrap();

    assert_eq!(created.login, login);
    assert_eq!(created.role, UserRole::User);
    assert_eq!(created.status, UserStatus::Active);
    assert_eq!(
        users.find_by_id(created.id).await.unwrap(),
        Some(created.clone())
    );
    let account = users.find_account_by_login(&login).await.unwrap().unwrap();
    assert_eq!(account.user, created);
    assert_eq!(account.password_hash.as_str(), "hash-1");
    assert!(
        users
            .find_account_by_login("no-such-login")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn a_taken_login_or_email_is_a_conflict_and_overwrites_nothing() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);
    let login = unique("taken");
    users.create(new_user(&login)).await.unwrap();

    let mut same_login = new_user(&login);
    same_login.email = format!("other-{login}@example.com");
    same_login.password_hash = PasswordHash::new("attacker".to_string());
    let mut same_email = new_user(&unique("other"));
    same_email.email = format!("{login}@example.com");

    assert!(matches!(
        users.create(same_login).await,
        Err(RepositoryError::Conflict(_))
    ));
    assert!(matches!(
        users.create(same_email).await,
        Err(RepositoryError::Conflict(_))
    ));
    let account = users.find_account_by_login(&login).await.unwrap().unwrap();
    assert_eq!(account.password_hash.as_str(), "hash-1");
}

#[tokio::test]
async fn upper_case_logins_are_refused_by_the_database() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);

    let result = users.create(new_user(&unique("Upper"))).await;

    assert!(
        matches!(result, Err(RepositoryError::Infrastructure(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn the_password_hash_is_replaced_only_if_unchanged() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);
    let id = users.create(new_user(&unique("cas"))).await.unwrap().id;
    let hash = |text: &str| PasswordHash::new(text.to_string());

    assert!(
        users
            .replace_password_hash(id, &hash("hash-1"), &hash("hash-2"))
            .await
            .unwrap()
    );
    // A second writer that read "hash-1" loses.
    assert!(
        !users
            .replace_password_hash(id, &hash("hash-1"), &hash("hash-3"))
            .await
            .unwrap()
    );
    let account = users.find_account_by_id(id).await.unwrap().unwrap();
    assert_eq!(account.password_hash.as_str(), "hash-2");
}

#[tokio::test]
async fn blocked_status_is_read_back() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let id = users.create(new_user(&unique("blocked"))).await.unwrap().id;

    sqlx::query("UPDATE users SET status = 'blocked' WHERE id = $1")
        .bind(id.0)
        .execute(pool.as_ref())
        .await
        .unwrap();

    let user = users.find_by_id(id).await.unwrap().unwrap();
    assert_eq!(user.status, UserStatus::Blocked);
}

fn session(user_id: UserId, byte: u8, start: OffsetDateTime) -> Session {
    let mut hash = [byte; 32];
    // The first bytes differ per call, so parallel tests do not reuse each other's keys.
    hash[..4].copy_from_slice(
        &u32::try_from(start.unix_timestamp() % 1_000_000)
            .expect("a timestamp modulo 10^6 fits in u32")
            .to_le_bytes(),
    );
    hash[4..8].copy_from_slice(&user_id.0.to_le_bytes());
    Session {
        token_hash: TokenHash(hash),
        user_id,
        created_at: start,
        last_seen_at: start,
        expires_at: start + Duration::hours(1),
    }
}

#[tokio::test]
async fn sessions_are_stored_touched_and_deleted() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let sessions = PostgresSessionRepository::new(pool);
    let user = users
        .create(new_user(&unique("sessions")))
        .await
        .unwrap()
        .id;
    let start = now();
    let first = session(user, 1, start);
    let second = session(user, 2, start);

    sessions.create(&first).await.unwrap();
    sessions.create(&second).await.unwrap();
    assert_eq!(
        sessions.find(&first.token_hash).await.unwrap(),
        Some(first.clone())
    );

    sessions
        .touch(&first.token_hash, start + Duration::minutes(5))
        .await
        .unwrap();
    let touched = sessions.find(&first.token_hash).await.unwrap().unwrap();
    assert_eq!(touched.last_seen_at, start + Duration::minutes(5));

    sessions.delete(&first.token_hash).await.unwrap();
    assert!(sessions.find(&first.token_hash).await.unwrap().is_none());
    assert!(sessions.find(&second.token_hash).await.unwrap().is_some());

    sessions.delete_for_user(user).await.unwrap();
    assert!(sessions.find(&second.token_hash).await.unwrap().is_none());
}

#[tokio::test]
async fn expired_and_idle_sessions_are_purged() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let sessions = PostgresSessionRepository::new(pool);
    let user = users.create(new_user(&unique("purge"))).await.unwrap().id;
    let start = now();
    let live = session(user, 3, start);
    let mut idle = session(user, 4, start);
    idle.last_seen_at = start - Duration::minutes(40);
    let mut expired = session(user, 5, start);
    expired.expires_at = start - Duration::seconds(1);
    for s in [&live, &idle, &expired] {
        sessions.create(s).await.unwrap();
    }

    sessions
        .delete_expired(start, start - Duration::minutes(30))
        .await
        .unwrap();

    assert!(sessions.find(&live.token_hash).await.unwrap().is_some());
    assert!(sessions.find(&idle.token_hash).await.unwrap().is_none());
    assert!(sessions.find(&expired.token_hash).await.unwrap().is_none());
}

#[tokio::test]
async fn deleting_a_user_deletes_their_sessions() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let sessions = PostgresSessionRepository::new(Arc::clone(&pool));
    let user = users.create(new_user(&unique("cascade"))).await.unwrap().id;
    let s = session(user, 6, now());
    sessions.create(&s).await.unwrap();

    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user.0)
        .execute(pool.as_ref())
        .await
        .unwrap();

    assert!(sessions.find(&s.token_hash).await.unwrap().is_none());
}

#[tokio::test]
async fn concurrent_attempts_are_each_counted() {
    let Some(pool) = database().await else { return };
    let attempts = Arc::new(PostgresLoginAttemptRepository::new(pool));
    let login = unique("parallel");
    let start = now();

    let tasks: Vec<_> = (0..20)
        .map(|_| {
            let attempts = Arc::clone(&attempts);
            let login = login.clone();
            tokio::spawn(async move {
                attempts
                    .admit(&login, start, &LockoutPolicy::DEFAULT)
                    .await
                    .unwrap()
            })
        })
        .collect();
    let mut allowed = 0;
    for task in tasks {
        if task.await.unwrap() == Admission::Allowed {
            allowed += 1;
        }
    }

    // Exactly the free attempts got through; the fifth one set the lock.
    assert_eq!(allowed, 5);
}

#[tokio::test]
async fn a_lock_expires_and_a_reset_clears_the_count() {
    let Some(pool) = database().await else { return };
    let attempts = PostgresLoginAttemptRepository::new(pool);
    let login = unique("lock");
    let start = now();
    let policy = LockoutPolicy::DEFAULT;

    for _ in 0..5 {
        assert_eq!(
            attempts.admit(&login, start, &policy).await.unwrap(),
            Admission::Allowed
        );
    }
    assert_eq!(
        attempts.admit(&login, start, &policy).await.unwrap(),
        Admission::Locked {
            until: start + Duration::seconds(30)
        }
    );
    let after_lock = start + Duration::seconds(30);
    assert_eq!(
        attempts.admit(&login, after_lock, &policy).await.unwrap(),
        Admission::Allowed
    );

    attempts.reset(&login).await.unwrap();
    for _ in 0..4 {
        assert_eq!(
            attempts.admit(&login, after_lock, &policy).await.unwrap(),
            Admission::Allowed
        );
    }
}

#[tokio::test]
async fn stale_attempts_are_purged() {
    let Some(pool) = database().await else { return };
    let attempts = PostgresLoginAttemptRepository::new(pool);
    let login = unique("stale");
    let long_ago = now() - Duration::days(2);
    let policy = LockoutPolicy::DEFAULT;
    for _ in 0..5 {
        attempts.admit(&login, long_ago, &policy).await.unwrap();
    }

    attempts
        .delete_stale(now() - Duration::days(1))
        .await
        .unwrap();

    // The count is gone: five more attempts are free again.
    for _ in 0..4 {
        assert_eq!(
            attempts.admit(&login, now(), &policy).await.unwrap(),
            Admission::Allowed
        );
    }
}

// ---- email verification and password reset ----

#[tokio::test]
async fn users_are_found_by_email_and_their_email_verified() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);
    let login = unique("verify");
    let email = format!("{login}@example.com");
    let created = users.create(new_user(&login)).await.unwrap();
    assert!(!created.email_verified);

    assert_eq!(
        users.find_by_email(&email).await.unwrap(),
        Some(created.clone())
    );
    assert!(
        !users
            .mark_email_verified(created.id, "other@example.com", now())
            .await
            .unwrap()
    );
    assert!(
        users
            .mark_email_verified(created.id, &email, now())
            .await
            .unwrap()
    );
    // Verifying again changes nothing and still reports the address.
    assert!(
        users
            .mark_email_verified(created.id, &email, now())
            .await
            .unwrap()
    );

    let found = users.find_by_id(created.id).await.unwrap().unwrap();
    assert_eq!(
        found,
        User {
            email_verified: true,
            ..created
        }
    );
}

#[tokio::test]
async fn a_reset_sets_the_password_hash_whatever_it_was() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(pool);
    let created = users.create(new_user(&unique("reset"))).await.unwrap();

    users
        .set_password_hash(created.id, &PasswordHash::new("hash-2".to_string()))
        .await
        .unwrap();

    let account = users.find_account_by_id(created.id).await.unwrap().unwrap();
    assert_eq!(account.password_hash.as_str(), "hash-2");
}

fn link(user: &User, purpose: LinkPurpose, created_at: OffsetDateTime) -> EmailLink {
    EmailLink {
        token_hash: SecretToken::generate()
            .expect("the OS random number generator works")
            .hash(),
        user_id: user.id,
        purpose,
        email: user.email.clone(),
        created_at,
        expires_at: created_at + purpose.lifetime(),
    }
}

#[tokio::test]
async fn an_email_link_is_found_and_taken_once() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let links = PostgresEmailLinkRepository::new(pool);
    let user = users.create(new_user(&unique("link"))).await.unwrap();
    let verify = link(&user, LinkPurpose::VerifyEmail, now());

    let admission = links
        .issue(&verify, &EmailLinkPolicy::DEFAULT)
        .await
        .unwrap();

    assert_eq!(admission, Admission::Allowed);
    assert_eq!(
        links
            .find(&verify.token_hash, LinkPurpose::VerifyEmail)
            .await
            .unwrap(),
        Some(verify.clone())
    );
    // A link of one purpose is no link of the other.
    assert_eq!(
        links
            .take(&verify.token_hash, LinkPurpose::ResetPassword)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        links
            .take(&verify.token_hash, LinkPurpose::VerifyEmail)
            .await
            .unwrap(),
        Some(verify.clone())
    );
    assert_eq!(
        links
            .take(&verify.token_hash, LinkPurpose::VerifyEmail)
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn concurrent_links_cannot_pass_the_daily_limit() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let links = Arc::new(PostgresEmailLinkRepository::new(pool));
    let user = users.create(new_user(&unique("limit"))).await.unwrap();
    let policy = EmailLinkPolicy {
        min_interval: Duration::ZERO,
        per_day: 3,
    };
    let at = now();

    let tasks: Vec<_> = (0..8)
        .map(|_| {
            let links = Arc::clone(&links);
            let next = link(&user, LinkPurpose::ResetPassword, at);
            tokio::spawn(async move { links.issue(&next, &policy).await.unwrap() })
        })
        .collect();
    let mut allowed = 0;
    for task in tasks {
        if task.await.unwrap() == Admission::Allowed {
            allowed += 1;
        }
    }

    assert_eq!(allowed, 3);
    // The other purpose has a limit of its own.
    let verify = link(&user, LinkPurpose::VerifyEmail, at);
    assert_eq!(
        links.issue(&verify, &policy).await.unwrap(),
        Admission::Allowed
    );
}

#[tokio::test]
async fn links_are_deleted_per_user_and_purpose_and_by_age() {
    let Some(pool) = database().await else { return };
    let users = PostgresUserRepository::new(Arc::clone(&pool));
    let links = PostgresEmailLinkRepository::new(pool);
    let user = users.create(new_user(&unique("purge"))).await.unwrap();
    let start = now() - Duration::days(30);
    let old = link(&user, LinkPurpose::VerifyEmail, start);
    let reset = link(&user, LinkPurpose::ResetPassword, start + Duration::days(1));
    let verify = link(&user, LinkPurpose::VerifyEmail, start + Duration::days(1));
    for each in [&old, &reset, &verify] {
        links.issue(each, &EmailLinkPolicy::DEFAULT).await.unwrap();
    }

    let purged = links
        .delete_created_before(start + Duration::hours(1))
        .await
        .unwrap();
    links
        .delete_for_user(user.id, LinkPurpose::ResetPassword)
        .await
        .unwrap();

    assert!(purged >= 1, "{purged}");
    let find = |hash, purpose| links.find(hash, purpose);
    assert_eq!(
        find(&old.token_hash, LinkPurpose::VerifyEmail)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        find(&reset.token_hash, LinkPurpose::ResetPassword)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        find(&verify.token_hash, LinkPurpose::VerifyEmail)
            .await
            .unwrap(),
        Some(verify.clone())
    );
}

#[tokio::test]
async fn a_link_for_an_unknown_user_is_not_stored() {
    let Some(pool) = database().await else { return };
    let links = PostgresEmailLinkRepository::new(pool);
    let ghost = User {
        id: UserId(i32::MAX),
        login: "ghost".to_string(),
        name: "Ghost".to_string(),
        email: "ghost@example.com".to_string(),
        email_verified: false,
        role: UserRole::User,
        status: UserStatus::Active,
    };

    let result = links
        .issue(
            &link(&ghost, LinkPurpose::VerifyEmail, now()),
            &EmailLinkPolicy::DEFAULT,
        )
        .await;

    assert!(
        matches!(result, Err(RepositoryError::NotFound(_))),
        "{result:?}"
    );
}
