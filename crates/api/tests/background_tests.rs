//! The work that runs next to the requests. Tokio's clock is paused, so waiting takes no time.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a failed unwrap fails the test that caused it"
)]

use rewardio_api::background::Background;
use rewardio_core::auth::{
    AuthAdapters, AuthPolicies, AuthService, DisplayName, Email, LinkPurpose, Login, NewPassword,
    Password, SessionPolicy, SignUp,
};
use rewardio_testing::{FakeHasher, ManualClock, MemoryAuthStore, RecordingMailer};
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;

struct Fixture {
    auth: Arc<AuthService>,
    store: Arc<MemoryAuthStore>,
    mailer: Arc<RecordingMailer>,
    clock: Arc<ManualClock>,
}

fn fixture() -> Fixture {
    let store = Arc::new(MemoryAuthStore::default());
    let mailer = Arc::new(RecordingMailer::default());
    let clock = Arc::new(ManualClock::starting_at(OffsetDateTime::UNIX_EPOCH));
    let auth = Arc::new(AuthService::new(
        AuthAdapters {
            store: Arc::<MemoryAuthStore>::clone(&store),
            hasher: Arc::new(FakeHasher::default()),
            mailer: Arc::<RecordingMailer>::clone(&mailer),
            clock: Arc::<ManualClock>::clone(&clock),
        },
        AuthPolicies::new(SessionPolicy::from_secs(1800, 43_200).unwrap()),
    ));
    Fixture {
        auth,
        store,
        mailer,
        clock,
    }
}

async fn sign_up(auth: &AuthService, login: &str) {
    let login = Login::parse(login).unwrap();
    let email = Email::parse(&format!("{}@example.com", login.as_str())).unwrap();
    let password = Password::new("correct horse battery staple".to_string());
    auth.sign_up(SignUp {
        password: NewPassword::check(password, &login, &email).unwrap(),
        name: DisplayName::parse("Alice").unwrap(),
        login,
        email,
    })
    .await
    .unwrap();
}

#[tokio::test(start_paused = true)]
async fn queued_emails_go_out_within_seconds() {
    let f = fixture();
    // One email waits from before the start, as after a restart.
    sign_up(&f.auth, "alice").await;
    let background = Background::default();
    background.start(&f.auth);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(f.mailer.sent().len(), 1);

    sign_up(&f.auth, "bob").await;
    sign_up(&f.auth, "carol").await;
    tokio::time::sleep(Duration::from_secs(3)).await;

    assert_eq!(f.mailer.sent().len(), 3);
    let to_carol = f.mailer.last("carol@example.com", LinkPurpose::VerifyEmail);
    assert!(to_carol.is_some());
    background.shut_down().await;
}

#[tokio::test(start_paused = true)]
async fn expired_records_are_purged_every_ten_minutes() {
    let f = fixture();
    sign_up(&f.auth, "alice").await;
    let background = Background::default();
    background.start(&f.auth);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(f.store.email_and_link_count(), (1, 1));

    f.clock.advance(time::Duration::days(2));
    tokio::time::sleep(Duration::from_mins(10)).await;

    assert_eq!(f.store.email_and_link_count(), (0, 0));
    background.shut_down().await;
}

#[tokio::test(start_paused = true)]
async fn a_shutdown_waits_for_the_work_of_a_request_but_not_forever() {
    for (work, waited) in [(3, 3), (60, 5)] {
        let background = Background::default();
        background
            .tasks()
            .spawn(tokio::time::sleep(Duration::from_secs(work)));
        let started = tokio::time::Instant::now();

        background.shut_down().await;

        assert_eq!(started.elapsed().as_secs(), waited);
    }
}
