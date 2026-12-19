mod common;

use async_trait::async_trait;
use axum::http::StatusCode;
use common::{PASSWORD, SESSION_SECS, Settings, TestApp};
use rewardio_core::{
    Account, NewUser, PasswordHash, RepositoryError, User, UserId, UserRepository, UserStatus,
};
use serde_json::json;
use std::sync::Arc;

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
    let app = TestApp::with(Settings {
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

    app.users
        .set_status(UserId(1), UserStatus::Blocked)
        .unwrap();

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

// ---- failures ----

/// A user repository whose database is down.
#[derive(Debug)]
struct BrokenUsers;

const DB_ERROR: &str = "connection refused by 10.0.0.5:5432";

fn broken() -> RepositoryError {
    RepositoryError::Infrastructure(DB_ERROR.to_string())
}

#[async_trait]
impl UserRepository for BrokenUsers {
    async fn create(&self, _user: NewUser) -> Result<User, RepositoryError> {
        Err(broken())
    }
    async fn find_by_id(&self, _id: UserId) -> Result<Option<User>, RepositoryError> {
        Err(broken())
    }
    async fn find_account_by_login(
        &self,
        _login: &str,
    ) -> Result<Option<Account>, RepositoryError> {
        Err(broken())
    }
    async fn find_account_by_id(&self, _id: UserId) -> Result<Option<Account>, RepositoryError> {
        Err(broken())
    }
    async fn replace_password_hash(
        &self,
        _id: UserId,
        _current: &PasswordHash,
        _new: &PasswordHash,
    ) -> Result<bool, RepositoryError> {
        Err(broken())
    }
}

#[tokio::test]
async fn database_errors_are_not_shown_to_clients() {
    let app = TestApp::with(Settings {
        users: Some(Arc::new(BrokenUsers)),
        ..Settings::default()
    });

    let signup = app.sign_up("alice").await;
    let signin = app.sign_in("alice", PASSWORD).await;

    for response in [signup, signin] {
        assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response.body, json!({ "error": "Internal server error" }));
    }
}
