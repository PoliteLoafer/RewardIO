//! The PostgreSQL auth store against a real database: the contract every storage implementation
//! keeps, and what only a database can show.
//!
//! `#[sqlx::test]` gives each test a new, migrated database on the server of `DATABASE_URL` and
//! drops it afterwards. Without a server the tests are reported as ignored; CI runs them with
//! `--include-ignored`.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a failed unwrap fails the test that caused it"
)]

use rewardio_core::StoreError;
use rewardio_core::auth::{
    AccountStore, DeliveryPolicy, DisplayName, Email, EmailLimits, EmailStore, LinkPurpose, Login,
    NewAccount, PasswordHash, PasswordVersion, Session, SessionStore, TokenHash, User, UserRole,
    UserStatus,
};
use rewardio_infra::auth::PostgresAuthStore;
use rewardio_testing::contract;
use sqlx::PgPool;
use sqlx::migrate::Migrator;
use time::{Duration, OffsetDateTime};

static MIGRATOR: Migrator = sqlx::migrate!("../api/migrations");

macro_rules! postgres_test {
    ($name:ident) => {
        #[sqlx::test(migrator = "MIGRATOR")]
        #[ignore = "needs a PostgreSQL server in DATABASE_URL"]
        async fn $name(pool: PgPool) {
            contract::$name(&PostgresAuthStore::new(pool)).await;
        }
    };
}

rewardio_testing::store_contract!(postgres_test);

async fn alice(store: &PostgresAuthStore) -> User {
    let account = NewAccount {
        login: Login::parse("alice").unwrap(),
        name: DisplayName::parse("Alice Smith").unwrap(),
        email: Email::parse("alice@example.com").unwrap(),
        role: UserRole::User,
        password_hash: PasswordHash::new("hash-1".to_string()),
    };
    let now = OffsetDateTime::now_utc();
    store.create_account(&account, now).await.unwrap()
}

fn session(user: &User) -> Session {
    let now = OffsetDateTime::now_utc();
    Session {
        token_hash: TokenHash([1; 32]),
        user_id: user.id,
        created_at: now,
        last_seen_at: now,
        expires_at: now + Duration::hours(1),
    }
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs a PostgreSQL server in DATABASE_URL"]
async fn a_blocked_user_gets_no_session_and_no_new_password(pool: PgPool) {
    let store = PostgresAuthStore::new(pool.clone());
    let user = alice(&store).await;
    sqlx::query("UPDATE users SET status = 'blocked', role = 'admin'")
        .execute(&pool)
        .await
        .unwrap();
    let link = TokenHash([2; 32]);
    let now = OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO email_links (token_hash, user_id, purpose, email, created_at, expires_at)
         VALUES ($1, $2, 'reset_password', 'alice@example.com', $3, $4)",
    )
    .bind(link.0.as_slice())
    .bind(user.id.0)
    .bind(now)
    .bind(now + Duration::hours(1))
    .execute(&pool)
    .await
    .unwrap();

    let opened = store
        .open_session(&session(&user), PasswordVersion(1))
        .await;
    let new_hash = PasswordHash::new("hash-2".to_string());
    let reset = store.reset_password(&link, &new_hash, now).await;

    assert_eq!(opened, Ok(false));
    assert_eq!(reset, Ok(false));
    let stored = store.find_account(user.id).await.unwrap().unwrap();
    assert_eq!(stored.user.status, UserStatus::Blocked);
    assert_eq!(stored.user.role, UserRole::Admin);
    assert_eq!(stored.password_hash.as_str(), "hash-1");
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs a PostgreSQL server in DATABASE_URL"]
async fn a_sign_in_waits_for_a_password_change_under_way(pool: PgPool) {
    let store = PostgresAuthStore::new(pool.clone());
    let user = alice(&store).await;
    let mut change = pool.begin().await.unwrap();
    sqlx::query("UPDATE users SET password_hash = 'hash-2', password_version = 2")
        .execute(&mut *change)
        .await
        .unwrap();

    let session = session(&user);
    let sign_in = store.open_session(&session, PasswordVersion(1));
    let commit = async {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        change.commit().await.unwrap();
    };
    let (opened, ()) = tokio::join!(sign_in, commit);

    assert_eq!(opened, Ok(false));
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs a PostgreSQL server in DATABASE_URL"]
async fn deleting_a_user_deletes_what_belongs_to_them(pool: PgPool) {
    let store = PostgresAuthStore::new(pool.clone());
    let user = alice(&store).await;
    let opened = store
        .open_session(&session(&user), PasswordVersion(1))
        .await;
    assert_eq!(opened, Ok(true));

    sqlx::query("DELETE FROM users")
        .execute(&pool)
        .await
        .unwrap();

    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM sessions")
        .fetch_one(&pool)
        .await
        .unwrap();
    let emails: i64 = sqlx::query_scalar("SELECT count(*) FROM email_outbox")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!((sessions, emails), (0, 0));
    let queued = store
        .queue_email(
            user.id,
            LinkPurpose::ResetPassword,
            OffsetDateTime::now_utc(),
            &EmailLimits::DEFAULT,
        )
        .await;
    assert!(
        matches!(queued, Err(StoreError::Unavailable(_))),
        "{queued:?}"
    );
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs a PostgreSQL server in DATABASE_URL"]
async fn the_database_refuses_what_the_domain_would_not_store(pool: PgPool) {
    let insert = |login: &'static str, email: &'static str| {
        sqlx::query(
            "INSERT INTO users (login, name, email, role, password_hash)
             VALUES ($1, 'x', $2, 'user', 'x')",
        )
        .bind(login)
        .bind(email)
        .execute(&pool)
    };

    insert("Alice", "alice@example.com").await.unwrap_err();
    insert("alice", "Alice@example.com").await.unwrap_err();

    // The database cannot check every rule. What gets past it is an error, not a wrong user.
    insert("not a login", "alice@example.com").await.unwrap();
    let email = Email::parse("alice@example.com").unwrap();
    let found = PostgresAuthStore::new(pool.clone())
        .find_user_by_email(&email)
        .await;
    assert!(matches!(found, Err(StoreError::Corrupt(_))), "{found:?}");
}

#[sqlx::test(migrator = "MIGRATOR")]
#[ignore = "needs a PostgreSQL server in DATABASE_URL"]
async fn an_address_written_by_hand_does_not_hold_up_other_emails(pool: PgPool) {
    let store = PostgresAuthStore::new(pool.clone());
    let alice = alice(&store).await;
    // Queued before alice's email, for an address that sign-up would refuse.
    sqlx::query(
        "WITH bob AS (
             INSERT INTO users (login, name, email, role, password_hash)
             VALUES ('bob', 'Bob', 'bob at example.com', 'user', 'x') RETURNING id
         )
         INSERT INTO email_outbox (user_id, purpose, requested_at, next_attempt_at)
         SELECT id, 'verify_email', now() - interval '1 hour', now() - interval '1 hour' FROM bob",
    )
    .execute(&pool)
    .await
    .unwrap();

    let now = OffsetDateTime::now_utc();
    let claim = |link| store.claim_email(link, now, &DeliveryPolicy::DEFAULT);
    let first = claim(&TokenHash([1; 32])).await.unwrap().unwrap();
    let second = claim(&TokenHash([2; 32])).await;

    assert_eq!(first.user_id, alice.id);
    assert_eq!(second, Ok(None));
    let status: String = sqlx::query_scalar("SELECT status FROM email_outbox WHERE user_id <> $1")
        .bind(alice.id.0)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "failed");
}
