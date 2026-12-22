mod common;

use common::{PASSWORD, fixture, password, sign_up_request};
use rewardio_core::{
    AuthError, AuthService, LinkPurpose, SecretToken, User, UserId, UserRole, UserStatus,
};
use std::sync::atomic::Ordering;
use time::Duration;

// ---- sign-up ----

#[tokio::test]
async fn sign_up_stores_a_normalized_user_with_a_hashed_password() {
    let f = fixture();

    let user = f
        .service
        .sign_up(sign_up_request("  Alice.Smith ", "Alice@Example.COM"))
        .await
        .unwrap();

    assert_eq!(
        user,
        User {
            id: user.id,
            login: "alice.smith".to_string(),
            name: "Alice Smith".to_string(),
            email: "alice@example.com".to_string(),
            email_verified: false,
            role: UserRole::User,
            status: UserStatus::Active,
        }
    );
    assert_eq!(f.users.hash_of(user.id), format!("fake:{PASSWORD}"));
}

#[tokio::test]
async fn sign_up_rejects_invalid_input() {
    let f = fixture();
    let mut bad_login = sign_up_request("a b", "a@example.com");
    let mut bad_email = sign_up_request("alice", "not-an-email");
    let mut bad_name = sign_up_request("alice", "a@example.com");
    bad_name.name = "   ".to_string();
    let mut short_password = sign_up_request("alice", "a@example.com");
    short_password.password = password("too short");
    bad_login.name = "Alice".to_string();
    bad_email.name = "Alice".to_string();

    for request in [bad_login, bad_email, bad_name, short_password] {
        let result = f.service.sign_up(request).await;
        assert!(
            matches!(result, Err(AuthError::InvalidInput(_))),
            "{result:?}"
        );
    }
}

#[tokio::test]
async fn sign_up_reports_a_taken_login_or_email() {
    let f = fixture();
    f.service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();

    let same_login = f
        .service
        .sign_up(sign_up_request("ALICE", "other@example.com"))
        .await;
    let same_email = f
        .service
        .sign_up(sign_up_request("bob", "Alice@example.com"))
        .await;

    assert_eq!(same_login, Err(AuthError::AlreadyExists));
    assert_eq!(same_email, Err(AuthError::AlreadyExists));
}

#[tokio::test]
async fn sign_up_reports_busy_when_hashing_is_at_capacity() {
    let f = fixture();
    f.hasher.busy.store(true, Ordering::SeqCst);

    let result = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await;

    assert_eq!(result, Err(AuthError::Busy));
}

// ---- sign-in ----

#[tokio::test]
async fn sign_in_starts_a_session_that_authenticates() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));

    let signed_in = f
        .service
        .sign_in(" Alice ", &password(PASSWORD))
        .await
        .unwrap();

    assert_eq!(signed_in.user.id, id);
    let session = f.sessions.get(&signed_in.token.hash()).unwrap();
    assert_eq!(session.user_id, id);
    assert_eq!(session.expires_at, f.clock_now() + Duration::hours(1));
    let user = f
        .service
        .authenticate(&signed_in.token.encode())
        .await
        .unwrap();
    assert_eq!(user.map(|u| u.id), Some(id));
}

#[tokio::test]
async fn wrong_password_and_unknown_login_fail_the_same_way() {
    let f = fixture();
    f.users.insert("alice", &format!("fake:{PASSWORD}"));

    let wrong_password = f.service.sign_in("alice", &password("guess")).await;
    let unknown_login = f.service.sign_in("mallory", &password(PASSWORD)).await;

    assert_eq!(wrong_password.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(unknown_login.unwrap_err(), AuthError::InvalidCredentials);
    // The unknown login still paid for a hash check, so it took as long.
    assert_eq!(f.hasher.dummy_checks.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_login_is_locked_after_five_failed_attempts() {
    let f = fixture();
    f.users.insert("alice", &format!("fake:{PASSWORD}"));

    for _ in 0..5 {
        let result = f.service.sign_in("alice", &password("guess")).await;
        assert_eq!(result.unwrap_err(), AuthError::InvalidCredentials);
    }
    let locked = f.service.sign_in("alice", &password(PASSWORD)).await;

    // Even the right password is refused while the login is locked.
    assert_eq!(
        locked.unwrap_err(),
        AuthError::TooManyAttempts {
            retry_after_secs: 30
        }
    );

    f.clock.advance(Duration::seconds(30));
    f.service
        .sign_in("alice", &password(PASSWORD))
        .await
        .unwrap();
    assert_eq!(
        f.attempts.failures("alice"),
        0,
        "a success resets the count"
    );
}

#[tokio::test]
async fn unknown_logins_are_locked_too() {
    let f = fixture();

    for _ in 0..5 {
        let _ = f.service.sign_in("nobody", &password("guess")).await;
    }
    let result = f.service.sign_in("nobody", &password("guess")).await;

    // The same answer as for a real account, so lockouts do not reveal which logins exist.
    assert_eq!(
        result.unwrap_err(),
        AuthError::TooManyAttempts {
            retry_after_secs: 30
        }
    );
}

#[tokio::test]
async fn implausible_input_is_refused_without_counting_or_hashing() {
    let f = fixture();

    let empty = f.service.sign_in("", &password(PASSWORD)).await;
    let not_a_login = f.service.sign_in("not a login", &password(PASSWORD)).await;
    let too_long = f
        .service
        .sign_in("alice", &password(&"x".repeat(129)))
        .await;

    assert_eq!(empty.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(not_a_login.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(too_long.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(f.attempts.failures("not a login"), 0);
    assert_eq!(f.attempts.failures("alice"), 0);
    assert_eq!(f.hasher.dummy_checks.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_blocked_account_cannot_sign_in() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    f.users.set_status(id, UserStatus::Blocked);

    let right_password = f.service.sign_in("alice", &password(PASSWORD)).await;
    let wrong_password = f.service.sign_in("alice", &password("guess")).await;

    assert_eq!(right_password.unwrap_err(), AuthError::AccountBlocked);
    // Without the password, a blocked account looks like any other.
    assert_eq!(wrong_password.unwrap_err(), AuthError::InvalidCredentials);
    assert_eq!(f.sessions.count_for(id), 0);
}

#[tokio::test]
async fn an_outdated_hash_is_replaced_at_sign_in() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("outdated:{PASSWORD}"));

    f.service
        .sign_in("alice", &password(PASSWORD))
        .await
        .unwrap();

    assert_eq!(f.users.hash_of(id), format!("fake:{PASSWORD}"));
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
    let (_, token) = signed_in_alice(&f).await;

    f.clock.advance(Duration::minutes(10));

    assert_eq!(f.service.authenticate(&token.encode()).await, Ok(None));
    assert!(f.sessions.get(&token.hash()).is_none());
}

#[tokio::test]
async fn an_active_session_still_ends_at_the_absolute_timeout() {
    let f = fixture();
    let (_, token) = signed_in_alice(&f).await;

    for _ in 0..6 {
        f.clock.advance(Duration::minutes(9));
        assert!(
            f.service
                .authenticate(&token.encode())
                .await
                .unwrap()
                .is_some()
        );
    }
    f.clock.advance(Duration::minutes(6));

    assert_eq!(f.service.authenticate(&token.encode()).await, Ok(None));
}

#[tokio::test]
async fn using_a_session_moves_last_seen_at_most_once_a_minute() {
    let f = fixture();
    let (_, token) = signed_in_alice(&f).await;
    let started = f.clock_now();

    f.clock.advance(Duration::seconds(30));
    f.service.authenticate(&token.encode()).await.unwrap();
    assert_eq!(f.sessions.get(&token.hash()).unwrap().last_seen_at, started);

    f.clock.advance(Duration::seconds(30));
    f.service.authenticate(&token.encode()).await.unwrap();
    assert_eq!(
        f.sessions.get(&token.hash()).unwrap().last_seen_at,
        started + Duration::minutes(1)
    );
}

#[tokio::test]
async fn blocking_a_user_ends_their_sessions() {
    let f = fixture();
    let (id, token) = signed_in_alice(&f).await;

    f.users.set_status(id, UserStatus::Blocked);

    assert_eq!(f.service.authenticate(&token.encode()).await, Ok(None));
    assert_eq!(f.sessions.count_for(id), 0);
}

#[tokio::test]
async fn sign_out_ends_only_that_session() {
    let f = fixture();
    let (id, first) = signed_in_alice(&f).await;
    let second = f
        .service
        .sign_in("alice", &password(PASSWORD))
        .await
        .unwrap()
        .token;

    f.service.sign_out(&first.encode()).await.unwrap();

    assert_eq!(f.service.authenticate(&first.encode()).await, Ok(None));
    assert!(
        f.service
            .authenticate(&second.encode())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(f.sessions.count_for(id), 1);
}

#[tokio::test]
async fn sign_out_everywhere_ends_all_sessions_of_the_user_only() {
    let f = fixture();
    let (alice, _) = signed_in_alice(&f).await;
    f.service
        .sign_in("alice", &password(PASSWORD))
        .await
        .unwrap();
    let bob = f.users.insert("bob", &format!("fake:{PASSWORD}"));
    f.service.sign_in("bob", &password(PASSWORD)).await.unwrap();

    f.service.sign_out_everywhere(alice).await.unwrap();

    assert_eq!(f.sessions.count_for(alice), 0);
    assert_eq!(f.sessions.count_for(bob), 1);
}

#[tokio::test]
async fn purge_deletes_expired_sessions() {
    let f = fixture();
    let (id, _) = signed_in_alice(&f).await;

    f.clock.advance(Duration::minutes(10));
    f.service.purge_expired().await.unwrap();

    assert_eq!(f.sessions.count_for(id), 0);
}

// ---- password change ----

const NEW_PASSWORD: &str = "a brand new long passphrase";

#[tokio::test]
async fn changing_the_password_ends_other_sessions_and_starts_a_new_one() {
    let f = fixture();
    let (id, old_token) = signed_in_alice(&f).await;
    let user = f
        .service
        .authenticate(&old_token.encode())
        .await
        .unwrap()
        .unwrap();

    let new_token = f
        .service
        .change_password(&user, &password(PASSWORD), &password(NEW_PASSWORD))
        .await
        .unwrap();

    assert_eq!(f.service.authenticate(&old_token.encode()).await, Ok(None));
    assert!(
        f.service
            .authenticate(&new_token.encode())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(f.sessions.count_for(id), 1);
    assert_eq!(
        f.service
            .sign_in("alice", &password(PASSWORD))
            .await
            .unwrap_err(),
        AuthError::InvalidCredentials
    );
    f.service
        .sign_in("alice", &password(NEW_PASSWORD))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_wrong_current_password_changes_nothing_and_counts_as_an_attempt() {
    let f = fixture();
    let (id, token) = signed_in_alice(&f).await;
    let user = f
        .service
        .authenticate(&token.encode())
        .await
        .unwrap()
        .unwrap();

    let result = f
        .service
        .change_password(&user, &password("guess"), &password(NEW_PASSWORD))
        .await;

    assert_eq!(result.unwrap_err(), AuthError::WrongCurrentPassword);
    assert_eq!(f.users.hash_of(id), format!("fake:{PASSWORD}"));
    assert_eq!(f.sessions.count_for(id), 1);
    assert_eq!(f.attempts.failures("alice"), 1);
}

#[tokio::test]
async fn a_weak_new_password_is_rejected() {
    let f = fixture();
    let (_, token) = signed_in_alice(&f).await;
    let user = f
        .service
        .authenticate(&token.encode())
        .await
        .unwrap()
        .unwrap();

    let result = f
        .service
        .change_password(&user, &password(PASSWORD), &password("short"))
        .await;

    assert!(
        matches!(result, Err(AuthError::InvalidInput(_))),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_password_change_cancels_reset_links() {
    let f = fixture();
    let (id, _) = signed_in_alice(&f).await;
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let reset_token = f.mailer.last_token(LinkPurpose::ResetPassword);
    let user = f.users.user(id);

    f.service
        .change_password(&user, &password(PASSWORD), &password(NEW_PASSWORD))
        .await
        .unwrap();

    assert_eq!(
        f.service
            .reset_password(&reset_token, &password("yet another long passphrase"))
            .await,
        Err(AuthError::InvalidLink)
    );
    assert_eq!(f.users.hash_of(id), format!("fake:{NEW_PASSWORD}"));
}

// ---- email verification ----

#[tokio::test]
async fn sign_up_emails_a_verification_link() {
    let f = fixture();

    let user = f
        .service
        .sign_up(sign_up_request("alice", "Alice@Example.com"))
        .await
        .unwrap();

    assert!(!user.email_verified);
    let (to, token) = f.mailer.last(LinkPurpose::VerifyEmail).unwrap();
    assert_eq!(to, "alice@example.com");
    assert_eq!(token.len(), 43);
    assert_eq!(f.links.count(), 1);
}

#[tokio::test]
async fn a_mail_failure_does_not_fail_sign_up() {
    let f = fixture();
    f.mailer.failing.store(true, Ordering::SeqCst);

    let user = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();

    assert_eq!(f.users.user(user.id).login, "alice");
    assert_eq!(f.mailer.count(), 0);
}

#[tokio::test]
async fn the_verification_link_verifies_the_email_once() {
    let f = fixture();
    let user = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::VerifyEmail);

    f.service.verify_email(&token).await.unwrap();

    assert!(f.users.user(user.id).email_verified);
    assert_eq!(f.links.count(), 0);
    assert_eq!(
        f.service.verify_email(&token).await,
        Err(AuthError::InvalidLink)
    );
}

#[tokio::test]
async fn an_expired_verification_link_is_refused() {
    let f = fixture();
    let user = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::VerifyEmail);

    f.clock.advance(Duration::hours(24));

    assert_eq!(
        f.service.verify_email(&token).await,
        Err(AuthError::InvalidLink)
    );
    assert!(!f.users.user(user.id).email_verified);
}

#[tokio::test]
async fn a_link_for_a_previous_address_verifies_nothing() {
    let f = fixture();
    let user = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::VerifyEmail);
    f.users.set_email(user.id, "alice@new.example");

    assert_eq!(
        f.service.verify_email(&token).await,
        Err(AuthError::InvalidLink)
    );
    assert!(!f.users.user(user.id).email_verified);
}

#[tokio::test]
async fn malformed_unknown_and_foreign_tokens_are_invalid_links() {
    let f = fixture();
    f.users.insert("alice", &format!("fake:{PASSWORD}"));
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let reset_token = f.mailer.last_token(LinkPurpose::ResetPassword);
    let unknown = SecretToken::generate().unwrap().encode();

    for token in ["", "not a token", unknown.as_str(), reset_token.as_str()] {
        assert_eq!(
            f.service.verify_email(token).await,
            Err(AuthError::InvalidLink),
            "{token}"
        );
    }
}

#[tokio::test]
async fn verification_emails_are_limited_and_stop_once_verified() {
    let f = fixture();
    let user = f
        .service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();

    assert_eq!(
        f.service.send_verification_email(&user).await,
        Err(AuthError::TooManyAttempts {
            retry_after_secs: 60
        })
    );
    f.clock.advance(Duration::minutes(1));
    f.service.send_verification_email(&user).await.unwrap();
    assert_eq!(f.mailer.count(), 2);

    // Either link works.
    let token = f.mailer.last_token(LinkPurpose::VerifyEmail);
    f.service.verify_email(&token).await.unwrap();
    let verified = f.users.user(user.id);
    assert_eq!(
        f.service.send_verification_email(&verified).await,
        Err(AuthError::EmailAlreadyVerified)
    );
}

#[tokio::test]
async fn purge_deletes_email_links_after_a_day() {
    let f = fixture();
    f.service
        .sign_up(sign_up_request("alice", "alice@example.com"))
        .await
        .unwrap();

    f.clock.advance(Duration::hours(23));
    f.service.purge_expired().await.unwrap();
    assert_eq!(f.links.count(), 1);

    // Older than a day: the daily limit no longer counts it.
    f.clock.advance(Duration::minutes(61));
    f.service.purge_expired().await.unwrap();
    assert_eq!(f.links.count(), 0);
}

// ---- password reset ----

const RESET_PASSWORD: &str = "a fresh password after a reset";

#[tokio::test]
async fn a_reset_is_emailed_only_for_an_active_account() {
    let f = fixture();
    let alice = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    let bob = f.users.insert("bob", &format!("fake:{PASSWORD}"));
    f.users.set_status(bob, UserStatus::Blocked);

    for email in [
        " Alice@Example.com",
        "nobody@example.com",
        "bob@example.com",
    ] {
        f.service.request_password_reset(email).await.unwrap();
    }

    assert_eq!(f.mailer.count(), 1);
    let (to, _) = f.mailer.last(LinkPurpose::ResetPassword).unwrap();
    assert_eq!(to, f.users.user(alice).email);
    assert!(matches!(
        f.service.request_password_reset("not an email").await,
        Err(AuthError::InvalidInput(_))
    ));
}

#[tokio::test]
async fn reset_requests_are_limited_without_saying_so() {
    let f = fixture();
    f.users.insert("alice", &format!("fake:{PASSWORD}"));

    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();

    assert_eq!(f.mailer.count(), 1);
}

#[tokio::test]
async fn a_reset_sets_the_password_ends_sessions_and_verifies_the_email() {
    let f = fixture();
    let (id, session) = signed_in_alice(&f).await;
    for _ in 0..5 {
        let _ = f.service.sign_in("alice", &password("wrong guess")).await;
    }
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::ResetPassword);

    f.service
        .reset_password(&token, &password(RESET_PASSWORD))
        .await
        .unwrap();

    assert_eq!(f.users.hash_of(id), format!("fake:{RESET_PASSWORD}"));
    assert_eq!(f.sessions.count_for(id), 0);
    assert_eq!(f.service.authenticate(&session.encode()).await, Ok(None));
    assert!(f.users.user(id).email_verified);
    assert_eq!(f.attempts.failures("alice"), 0);
    // The link worked once, and the new password signs in.
    assert_eq!(
        f.service
            .reset_password(&token, &password("one more long passphrase"))
            .await,
        Err(AuthError::InvalidLink)
    );
    f.service
        .sign_in("alice", &password(RESET_PASSWORD))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_failed_reset_leaves_the_link_working() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::ResetPassword);

    let weak = f.service.reset_password(&token, &password("short")).await;
    f.hasher.busy.store(true, Ordering::SeqCst);
    let busy = f
        .service
        .reset_password(&token, &password(RESET_PASSWORD))
        .await;
    f.hasher.busy.store(false, Ordering::SeqCst);

    assert!(matches!(weak, Err(AuthError::InvalidInput(_))), "{weak:?}");
    assert_eq!(busy, Err(AuthError::Busy));
    f.service
        .reset_password(&token, &password(RESET_PASSWORD))
        .await
        .unwrap();
    assert_eq!(f.users.hash_of(id), format!("fake:{RESET_PASSWORD}"));
}

#[tokio::test]
async fn a_reset_link_expires_after_an_hour() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::ResetPassword);

    f.clock.advance(Duration::hours(1));

    assert_eq!(
        f.service
            .reset_password(&token, &password(RESET_PASSWORD))
            .await,
        Err(AuthError::InvalidLink)
    );
    assert_eq!(f.users.hash_of(id), format!("fake:{PASSWORD}"));
}

#[tokio::test]
async fn a_blocked_account_cannot_be_reset() {
    let f = fixture();
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    f.service
        .request_password_reset("alice@example.com")
        .await
        .unwrap();
    let token = f.mailer.last_token(LinkPurpose::ResetPassword);
    f.users.set_status(id, UserStatus::Blocked);

    assert_eq!(
        f.service
            .reset_password(&token, &password(RESET_PASSWORD))
            .await,
        Err(AuthError::AccountBlocked)
    );
    assert_eq!(f.users.hash_of(id), format!("fake:{PASSWORD}"));
}

// ---- helpers ----

async fn signed_in_alice(f: &common::Fixture) -> (UserId, SecretToken) {
    let id = f.users.insert("alice", &format!("fake:{PASSWORD}"));
    let signed_in = f
        .service
        .sign_in("alice", &password(PASSWORD))
        .await
        .expect("alice signs in with her password");
    (id, signed_in.token)
}

impl common::Fixture {
    fn clock_now(&self) -> time::OffsetDateTime {
        rewardio_core::Clock::now(self.clock.as_ref())
    }
}
