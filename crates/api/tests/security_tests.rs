#[expect(dead_code, reason = "this file needs only part of the shared test app")]
mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{PASSWORD, Settings, TestApp, json_request, request};
use serde_json::json;

#[tokio::test]
async fn every_response_carries_the_security_headers() {
    let app = TestApp::new();

    for response in [
        app.sign_up("alice").await,
        app.get("/api/me", None).await,
        app.get("/api/no-such-route", None).await,
    ] {
        assert_eq!(response.header("cache-control"), "no-store");
        assert_eq!(response.header("x-content-type-options"), "nosniff");
        assert_eq!(response.header("x-frame-options"), "DENY");
        assert_eq!(response.header("referrer-policy"), "no-referrer");
        assert_eq!(
            response.header("content-security-policy"),
            "default-src 'none'; frame-ancestors 'none'"
        );
    }
}

fn signin_with_headers(headers: &[(&'static str, &'static str)]) -> axum::http::Request<Body> {
    let mut request = json_request(
        "POST",
        "/api/signin",
        &json!({ "login": "alice", "password": PASSWORD }),
        None,
    );
    for (name, value) in headers {
        request
            .headers_mut()
            .insert(*name, value.parse().expect("test header values are valid"));
    }
    request
}

#[tokio::test]
async fn writes_from_another_site_are_rejected() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let by_fetch_metadata = app
        .send(signin_with_headers(&[("sec-fetch-site", "cross-site")]))
        .await;
    let by_origin = app
        .send(signin_with_headers(&[
            ("origin", "https://evil.example"),
            ("host", "app.example.com"),
        ]))
        .await;

    for response in [by_fetch_metadata, by_origin] {
        assert_eq!(response.status, StatusCode::FORBIDDEN);
        assert_eq!(
            response.body,
            json!({ "error": "Cross-site request rejected" })
        );
        assert!(response.headers.get("set-cookie").is_none());
    }
}

#[tokio::test]
async fn same_origin_writes_and_cross_site_reads_pass() {
    let app = TestApp::new();
    app.sign_up("alice").await;

    let same_origin = app
        .send(signin_with_headers(&[
            ("sec-fetch-site", "same-origin"),
            ("origin", "http://localhost:5173"),
            ("host", "localhost:5173"),
        ]))
        .await;
    let cookie = same_origin.cookie();
    let mut read = request("GET", "/api/me", Some(&cookie), Body::empty());
    read.headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    let cross_site_read = app.send(read).await;

    assert_eq!(same_origin.status, StatusCode::OK);
    assert_eq!(cross_site_read.status, StatusCode::OK);
}

fn signin_from(forwarded_for: &'static str) -> axum::http::Request<Body> {
    signin_with_headers(&[("x-forwarded-for", forwarded_for)])
}

#[tokio::test]
async fn password_routes_are_rate_limited_per_client() {
    let app = TestApp::with(&Settings {
        requests_per_minute: 3,
        trusted_proxy_hops: 1,
        ..Settings::default()
    });

    for _ in 0..3 {
        let response = app.send(signin_from("203.0.113.7")).await;
        assert_eq!(response.status, StatusCode::UNAUTHORIZED);
    }
    let limited = app.send(signin_from("203.0.113.7")).await;
    // A forged entry in front of the proxy's does not make a new client.
    let spoofed = app.send(signin_from("198.51.100.99, 203.0.113.7")).await;
    let other_client = app.send(signin_from("198.51.100.1")).await;

    assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        limited.body,
        json!({ "error": "Too many requests, try again later" })
    );
    let retry_after: u64 = limited.header("retry-after").parse().unwrap();
    assert!((1..=60).contains(&retry_after), "{retry_after}");
    assert_eq!(spoofed.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(other_client.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ipv4_clients_behind_a_dual_stack_proxy_have_their_own_limits() {
    let app = TestApp::with(&Settings {
        requests_per_minute: 1,
        trusted_proxy_hops: 1,
        ..Settings::default()
    });

    for (entry, status) in [
        ("::ffff:203.0.113.7", StatusCode::UNAUTHORIZED),
        ("::ffff:198.51.100.1", StatusCode::UNAUTHORIZED),
        // The first client again, as another proxy might write it.
        ("203.0.113.7:51234", StatusCode::TOO_MANY_REQUESTS),
    ] {
        assert_eq!(app.send(signin_from(entry)).await.status, status, "{entry}");
    }
}

#[tokio::test]
async fn signup_counts_against_the_same_limit() {
    let app = TestApp::with(&Settings {
        requests_per_minute: 1,
        ..Settings::default()
    });

    assert_eq!(app.sign_up("alice").await.status, StatusCode::CREATED);
    assert_eq!(
        app.sign_up("bob").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn routes_that_send_or_use_emailed_links_are_rate_limited() {
    for (uri, body) in [
        (
            "/api/password/forgot",
            json!({ "email": "alice@example.com" }),
        ),
        (
            "/api/password/reset",
            json!({ "token": "x", "new_password": "x" }),
        ),
        ("/api/email/verify", json!({ "token": "x" })),
        ("/api/me/verification-email", json!({})),
    ] {
        let app = TestApp::with(&Settings {
            requests_per_minute: 1,
            ..Settings::default()
        });

        app.post(uri, body.clone(), None).await;
        let limited = app.post(uri, body, None).await;

        assert_eq!(limited.status, StatusCode::TOO_MANY_REQUESTS, "{uri}");
    }
}

#[tokio::test]
async fn reading_the_session_is_not_rate_limited() {
    let app = TestApp::with(&Settings {
        requests_per_minute: 1,
        ..Settings::default()
    });

    for _ in 0..5 {
        assert_eq!(
            app.get("/api/me", None).await.status,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[tokio::test]
async fn oversized_bodies_are_refused() {
    let app = TestApp::new();

    let response = app
        .post(
            "/api/signin",
            json!({ "login": "a".repeat(20_000), "password": PASSWORD }),
            None,
        )
        .await;

    assert_eq!(response.status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        response.body,
        json!({ "error": "Request body is too large" })
    );
}
