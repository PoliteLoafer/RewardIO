mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{PASSWORD, SESSION_SECS, Settings, TestApp};
use rewardio_core::auth::LinkPurpose;
use serde_json::json;
use time::Duration;

const NEW_PASSWORD: &str = "a brand new long passphrase";

// ---- sign-up ----

#[tokio::test]
async fn signup_creates_an_account_without_signing_in() {
    let app = TestApp::new();

    let response = app
        .post(
            "/api/signup",
            json!({
                "login": " Alice ",
                "password": PASSWORD,
                "name": "Alice Smith",
                "email": "Alice@Example.com",
            }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::CREATED);
    assert_eq!(
        response.body,
        json!({
            "login": "alice",
            "name": "Alice Smith",
            "email": "alice@example.com",
            "email_verified": false,
            "role": "User",
        })
    );
    assert!(response.headers.get("set-cookie").is_none());
}

#[tokio::test]
async fn signup_rejects_a_short_password() {
    let app = TestApp::new();

    let response = app
        .post(
            "/api/signup",
            json!({
                "login": "alice",
                "password": "short",
                "name": "Alice",
                "email": "alice@example.com",
            }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        response.body,
        json!({ "error": "password must be 15 to 128 characters long" })
    );
}

#[tokio::test]
async fn signup_with_a_taken_login_is_a_conflict() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let response = app
        .post(
            "/api/signup",
            json!({
                "login": "ALICE",
                "password": "another long password",
                "name": "Mallory",
                "email": "mallory@example.com",
            }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.body,
        json!({ "error": "Login or email is already taken" })
    );
    // The first account keeps its password.
    assert_eq!(app.sign_in("alice", PASSWORD).await.status, StatusCode::OK);
}

// ---- sign-in ----

#[tokio::test]
async fn signin_sets_a_hardened_session_cookie() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let response = app.sign_in("Alice", PASSWORD).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(response.body["login"], "alice");
    let set_cookie = response.header("set-cookie");
    let token = set_cookie
        .strip_prefix("rewardio_session=")
        .and_then(|rest| rest.split(';').next())
        .unwrap();
    assert_eq!(token.len(), 43, "{set_cookie}");
    assert_eq!(
        set_cookie,
        format!(
            "rewardio_session={token}; Path=/; Max-Age={SESSION_SECS}; HttpOnly; SameSite=Strict"
        )
    );
}

#[tokio::test]
async fn over_https_the_cookie_is_secure_and_host_bound() {
    let app = TestApp::with(&Settings {
        cookie_secure: true,
        ..Settings::default()
    });
    app.sign_up("alice").await;

    let response = app.sign_in("alice", PASSWORD).await;

    let set_cookie = response.header("set-cookie");
    assert!(
        set_cookie.starts_with("__Host-rewardio_session="),
        "{set_cookie}"
    );
    assert!(
        set_cookie.ends_with("; HttpOnly; SameSite=Strict; Secure"),
        "{set_cookie}"
    );
    let me = app.get("/api/me", Some(&response.cookie())).await;
    assert_eq!(me.status, StatusCode::OK);
}

#[tokio::test]
async fn wrong_password_and_unknown_login_get_the_same_answer() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let wrong_password = app.sign_in("alice", "wrong password").await;
    let unknown_login = app.sign_in("nobody", PASSWORD).await;

    for response in [wrong_password, unknown_login] {
        assert_eq!(response.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.body,
            json!({ "error": "Invalid login or password" })
        );
        assert!(response.headers.get("set-cookie").is_none());
    }
}

#[tokio::test]
async fn a_login_is_locked_after_five_failed_attempts() {
    let app = TestApp::new();
    app.sign_up("alice").await;
    for _ in 0..5 {
        assert_eq!(
            app.sign_in("alice", "wrong password").await.status,
            StatusCode::UNAUTHORIZED
        );
    }

    // Locked: even the right password is refused for now.
    let response = app.sign_in("alice", PASSWORD).await;

    assert_eq!(response.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.header("retry-after"), "30");
    assert_eq!(
        response.body,
        json!({ "error": "Too many attempts, try again later" })
    );
}

#[tokio::test]
async fn signing_in_again_ends_the_previous_session() {
    let app = TestApp::new();
    let first = app.signed_in("alice").await;

    let request = common::json_request(
        "POST",
        "/api/signin",
        &json!({ "login": "alice", "password": PASSWORD }),
        Some(&first),
    );
    let second = app.send(request).await;

    assert_eq!(second.status, StatusCode::OK);
    assert_eq!(
        app.get("/api/me", Some(&first)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.get("/api/me", Some(&second.cookie())).await.status,
        StatusCode::OK
    );
}

// ---- session ----

#[tokio::test]
async fn me_returns_the_user_of_a_live_session() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    let response = app.get("/api/me", Some(&cookie)).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body,
        json!({
            "login": "alice",
            "name": "Alice Smith",
            "email": "alice@example.com",
            "email_verified": false,
            "role": "User",
        })
    );
}

#[tokio::test]
async fn me_without_a_valid_session_is_unauthorized() {
    let app = TestApp::new();

    for cookie in [None, Some("rewardio_session=garbage"), Some("other=1")] {
        let response = app.get("/api/me", cookie).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED, "{cookie:?}");
        assert_eq!(response.body, json!({ "error": "Unauthorized" }));
    }
}

#[tokio::test]
async fn logout_ends_the_session_and_clears_the_cookie() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    let response = app.post("/api/logout", json!(null), Some(&cookie)).await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert_eq!(
        response.header("set-cookie"),
        "rewardio_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict"
    );
    // The old cookie is dead on the server too, not only deleted in the browser.
    assert_eq!(
        app.get("/api/me", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn logout_without_a_session_still_clears_the_cookie() {
    let app = TestApp::new();

    let response = app.post("/api/logout", json!(null), None).await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(response.header("set-cookie").contains("Max-Age=0"));
}

#[tokio::test]
async fn logout_all_ends_every_session_of_the_user() {
    let app = TestApp::new();
    let laptop = app.signed_in("alice").await;
    let phone = app.sign_in("alice", PASSWORD).await.cookie();

    let response = app
        .post("/api/logout-all", json!(null), Some(&laptop))
        .await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(response.header("set-cookie").contains("Max-Age=0"));
    for cookie in [&laptop, &phone] {
        assert_eq!(
            app.get("/api/me", Some(cookie)).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[tokio::test]
async fn logout_all_needs_a_session() {
    let app = TestApp::new();

    let response = app.post("/api/logout-all", json!(null), None).await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    assert_eq!(response.body, json!({ "error": "Unauthorized" }));
}

#[tokio::test]
async fn a_blocked_user_is_signed_out_and_cannot_sign_in() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    app.block("alice");

    assert_eq!(
        app.get("/api/me", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let response = app.sign_in("alice", PASSWORD).await;
    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(response.body, json!({ "error": "Account is blocked" }));
}

// ---- password change ----

fn change(current: &str, new: &str) -> serde_json::Value {
    json!({ "current_password": current, "new_password": new })
}

#[tokio::test]
async fn changing_the_password_rotates_every_session() {
    let app = TestApp::new();
    let laptop = app.signed_in("alice").await;
    let phone = app.sign_in("alice", PASSWORD).await.cookie();

    let response = app
        .put(
            "/api/me/password",
            change(PASSWORD, NEW_PASSWORD),
            Some(&laptop),
        )
        .await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    let renewed = response.cookie();
    assert_ne!(renewed, laptop);
    assert_eq!(
        app.get("/api/me", Some(&renewed)).await.status,
        StatusCode::OK
    );
    for old in [&laptop, &phone] {
        assert_eq!(
            app.get("/api/me", Some(old)).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        app.sign_in("alice", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.sign_in("alice", NEW_PASSWORD).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn changing_the_password_needs_the_current_one() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    let response = app
        .put(
            "/api/me/password",
            change("wrong password", NEW_PASSWORD),
            Some(&cookie),
        )
        .await;

    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(
        response.body,
        json!({ "error": "Current password is incorrect" })
    );
    assert_eq!(
        app.get("/api/me", Some(&cookie)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn a_weak_new_password_is_rejected() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    let response = app
        .put("/api/me/password", change(PASSWORD, "short"), Some(&cookie))
        .await;

    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        response.body,
        json!({ "error": "password must be 15 to 128 characters long" })
    );
}

#[tokio::test]
async fn changing_the_password_needs_a_session() {
    let app = TestApp::new();

    let response = app
        .put("/api/me/password", change(PASSWORD, NEW_PASSWORD), None)
        .await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

// ---- email verification ----

const INVALID_LINK: &str = "Link is invalid or has expired";

#[tokio::test]
async fn signup_emails_a_verification_link() {
    let app = TestApp::new();

    app.sign_up("alice").await;
    app.deliver_emails().await;

    let sent = app.mailer.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "alice@example.com");
    assert_eq!(sent[0].purpose, LinkPurpose::VerifyEmail);
}

#[tokio::test]
async fn the_emailed_link_verifies_the_email_once() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;
    let token = app.emailed_token("alice", LinkPurpose::VerifyEmail).await;

    // No session needed: the link may be opened on another device.
    let response = app
        .post("/api/email/verify", json!({ "token": token }), None)
        .await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert_eq!(response.body, serde_json::Value::Null);
    let me = app.get("/api/me", Some(&cookie)).await;
    assert_eq!(me.body["email_verified"], json!(true));

    let again = app
        .post("/api/email/verify", json!({ "token": token }), None)
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(again.body, json!({ "error": INVALID_LINK }));
}

#[tokio::test]
async fn an_unknown_verification_token_is_refused() {
    let app = TestApp::new();

    for token in [
        "",
        "not-a-token",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        let response = app
            .post("/api/email/verify", json!({ "token": token }), None)
            .await;

        assert_eq!(response.status, StatusCode::BAD_REQUEST, "{token}");
        assert_eq!(response.body, json!({ "error": INVALID_LINK }));
    }
}

#[tokio::test]
async fn a_new_verification_email_can_be_requested_five_times_a_day() {
    let app = TestApp::new();
    let mut cookie = app.signed_in("alice").await;

    // The first of the five went out at sign-up.
    for _ in 1..5 {
        app.clock.advance(Duration::minutes(1));
        let response = app
            .post("/api/me/verification-email", json!({}), Some(&cookie))
            .await;
        assert_eq!(response.status, StatusCode::NO_CONTENT);
    }
    app.deliver_emails().await;
    assert_eq!(app.mailer.sent().len(), 5);

    app.clock.advance(Duration::minutes(1));
    let over_limit = app
        .post("/api/me/verification-email", json!({}), Some(&cookie))
        .await;
    assert_eq!(over_limit.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        over_limit.body,
        json!({ "error": "Too many attempts, try again later" })
    );
    // Until the one from sign-up is a day old: 24 hours less the five minutes that passed.
    assert_eq!(over_limit.header("retry-after"), "86100");

    app.clock.advance(Duration::seconds(86_100));
    cookie = app.sign_in("alice", PASSWORD).await.cookie();
    let next_day = app
        .post("/api/me/verification-email", json!({}), Some(&cookie))
        .await;
    assert_eq!(next_day.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_second_verification_email_waits_a_minute() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;

    let response = app
        .post("/api/me/verification-email", json!({}), Some(&cookie))
        .await;

    assert_eq!(response.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.header("retry-after"), "60");
    app.deliver_emails().await;
    assert_eq!(app.mailer.sent().len(), 1);
}

#[tokio::test]
async fn a_verified_email_needs_no_new_link() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;
    let token = app.emailed_token("alice", LinkPurpose::VerifyEmail).await;
    app.post("/api/email/verify", json!({ "token": token }), None)
        .await;

    let response = app
        .post("/api/me/verification-email", json!({}), Some(&cookie))
        .await;

    assert_eq!(response.status, StatusCode::CONFLICT);
    assert_eq!(
        response.body,
        json!({ "error": "Email is already verified" })
    );
}

#[tokio::test]
async fn a_new_verification_email_needs_a_session() {
    let app = TestApp::new();

    let response = app
        .post("/api/me/verification-email", json!({}), None)
        .await;

    assert_eq!(response.status, StatusCode::UNAUTHORIZED);
}

// ---- password reset ----

const RESET_PASSWORD: &str = "a fresh password after a reset";

async fn forgot(app: &TestApp, email: &str) -> common::TestResponse {
    app.post("/api/password/forgot", json!({ "email": email }), None)
        .await
}

#[tokio::test]
async fn forgot_password_answers_the_same_for_known_and_unknown_emails() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let known = forgot(&app, "Alice@Example.com").await;
    let unknown = forgot(&app, "nobody@example.com").await;

    for response in [&known, &unknown] {
        assert_eq!(response.status, StatusCode::ACCEPTED);
        assert_eq!(response.body, serde_json::Value::Null);
    }
    app.deliver_emails().await;
    let resets: Vec<_> = app
        .mailer
        .sent()
        .into_iter()
        .filter(|sent| sent.purpose == LinkPurpose::ResetPassword)
        .collect();
    assert_eq!(resets.len(), 1);
    assert_eq!(resets[0].to, "alice@example.com");
}

#[tokio::test]
async fn forgot_password_rejects_a_malformed_email() {
    let app = TestApp::new();

    let response = forgot(&app, "not an email").await;

    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        response.body,
        json!({ "error": "email address is not valid" })
    );
}

#[tokio::test]
async fn a_reset_sets_the_password_and_ends_every_session() {
    let app = TestApp::new();
    let cookie = app.signed_in("alice").await;
    forgot(&app, "alice@example.com").await;
    let token = app.emailed_token("alice", LinkPurpose::ResetPassword).await;

    let response = app
        .post(
            "/api/password/reset",
            json!({ "token": token, "new_password": RESET_PASSWORD }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::NO_CONTENT);
    assert!(response.headers.get("set-cookie").is_none());
    assert_eq!(
        app.get("/api/me", Some(&cookie)).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.sign_in("alice", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    let signed_in = app.sign_in("alice", RESET_PASSWORD).await;
    assert_eq!(signed_in.status, StatusCode::OK);
    // The link reached the mailbox, so the address is verified too.
    assert_eq!(signed_in.body["email_verified"], json!(true));

    let again = app
        .post(
            "/api/password/reset",
            json!({ "token": token, "new_password": "one more long passphrase" }),
            None,
        )
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(again.body, json!({ "error": INVALID_LINK }));
}

#[tokio::test]
async fn a_reset_rejects_a_weak_password_and_keeps_the_link() {
    let app = TestApp::new();
    app.sign_up("alice").await;
    forgot(&app, "alice@example.com").await;
    let token = app.emailed_token("alice", LinkPurpose::ResetPassword).await;

    let weak = app
        .post(
            "/api/password/reset",
            json!({ "token": token, "new_password": "short" }),
            None,
        )
        .await;
    let retry = app
        .post(
            "/api/password/reset",
            json!({ "token": token, "new_password": RESET_PASSWORD }),
            None,
        )
        .await;

    assert_eq!(weak.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        weak.body,
        json!({ "error": "password must be 15 to 128 characters long" })
    );
    assert_eq!(retry.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_reset_with_an_unknown_token_is_refused() {
    let app = TestApp::new();

    let response = app
        .post(
            "/api/password/reset",
            json!({ "token": "not-a-token", "new_password": RESET_PASSWORD }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::BAD_REQUEST);
    assert_eq!(response.body, json!({ "error": INVALID_LINK }));
}

#[tokio::test]
async fn a_blocked_account_cannot_be_reset() {
    let app = TestApp::new();
    app.sign_up("alice").await;
    forgot(&app, "alice@example.com").await;
    let token = app.emailed_token("alice", LinkPurpose::ResetPassword).await;
    app.block("alice");

    let response = app
        .post(
            "/api/password/reset",
            json!({ "token": token, "new_password": RESET_PASSWORD }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::FORBIDDEN);
    assert_eq!(response.body, json!({ "error": "Account is blocked" }));
}

// ---- request bodies ----

#[tokio::test]
async fn a_body_that_cannot_be_read_gets_a_json_error() {
    let app = TestApp::new();
    let json_type = Some("application/json");

    for (content_type, body, status, error) in [
        (
            json_type,
            r#"{"login": "alice", "password": "hunter2-hunter2"#,
            StatusCode::BAD_REQUEST,
            "Request body is not valid JSON",
        ),
        (
            json_type,
            r#"{"login": "alice", "password": 12345678}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
            "Request body has a missing field or a field of the wrong type",
        ),
        (
            None,
            r#"{"login": "alice", "password": "hunter2-hunter2"}"#,
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Request body must be application/json",
        ),
    ] {
        let mut request = common::request("POST", "/api/signin", None, Body::from(body));
        if let Some(content_type) = content_type {
            let value = content_type.parse().unwrap();
            request.headers_mut().insert("content-type", value);
        }
        let response = app.send(request).await;

        assert_eq!(response.status, status, "{body}");
        // The whole answer: nothing of the body, which holds a password, is repeated.
        assert_eq!(response.body, json!({ "error": error }));
    }
}

// ---- failures ----

#[tokio::test]
async fn database_errors_are_not_shown_to_clients() {
    let app = TestApp::new();
    app.store.break_down("connection refused by 10.0.0.5:5432");

    for response in [
        app.sign_up("alice").await,
        app.sign_in("alice", PASSWORD).await,
    ] {
        assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.body, json!({ "error": "Internal server error" }));
    }
}

#[tokio::test]
async fn forgot_password_does_not_wait_for_the_work_it_starts() {
    let app = TestApp::new();
    app.store.break_down("connection refused by 10.0.0.5:5432");

    // The answer cannot depend on what the database says about the address: it is not asked yet.
    let response = forgot(&app, "alice@example.com").await;

    assert_eq!(response.status, StatusCode::ACCEPTED);
}
