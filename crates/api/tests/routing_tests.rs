//! What the router answers outside the features: unknown routes, and the site if it serves one.

#[expect(dead_code, reason = "this file needs only part of the shared test app")]
mod common;

use axum::body::Body;
use axum::http::StatusCode;
use common::{Settings, TestApp, TestResponse, request};
use serde_json::json;
use std::path::PathBuf;

fn with_site() -> TestApp {
    let site = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/site");
    TestApp::with(&Settings {
        frontend: Some(site),
        ..Settings::default()
    })
}

#[track_caller]
fn assert_json_404(response: &TestResponse) {
    assert_eq!(response.status, StatusCode::NOT_FOUND);
    assert_eq!(response.body, json!({ "error": "Not found" }));
}

#[tokio::test]
async fn unknown_routes_and_methods_get_json_errors() {
    let app = TestApp::new();

    for path in ["/", "/reset-password", "/api", "/api/", "/api/nothing"] {
        assert_json_404(&app.get(path, None).await);
    }
    let wrong_method = app
        .send(request("DELETE", "/api/signin", None, Body::empty()))
        .await;
    assert_eq!(wrong_method.status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(wrong_method.header("allow"), "POST");
    assert_eq!(wrong_method.body, json!({ "error": "Method not allowed" }));
}

#[tokio::test]
async fn the_site_answers_its_own_routes_with_the_app() {
    let app = with_site();

    for path in ["/", "/reset-password", "/some/deep/page"] {
        let response = app.get(path, None).await;

        assert_eq!(response.status, StatusCode::OK, "{path}");
        assert_eq!(response.header("content-type"), "text/html");
        assert_eq!(
            response.body,
            json!("<!doctype html><title>test site</title>\n")
        );
        // A new version of the site is seen at once.
        assert_eq!(response.header("cache-control"), "no-cache");
        // The page may load its own files, nothing from elsewhere, and may not be framed.
        let policy = response.header("content-security-policy");
        assert!(policy.starts_with("default-src 'self';"), "{policy}");
        assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
        assert_eq!(response.header("referrer-policy"), "no-referrer");
        assert_eq!(response.header("x-content-type-options"), "nosniff");
    }
}

#[tokio::test]
async fn hashed_assets_are_cached_and_missing_ones_are_not() {
    let app = with_site();

    let asset = app.get("/assets/app-1a2b3c4d.js", None).await;
    let missing = app.get("/assets/app-00000000.js", None).await;

    assert_eq!(asset.status, StatusCode::OK);
    assert_eq!(asset.header("content-type"), "text/javascript");
    assert_eq!(
        asset.header("cache-control"),
        "public, max-age=31536000, immutable"
    );
    // Not the app's HTML, which a browser would try to run as a script.
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert_eq!(missing.header("cache-control"), "no-store");
}

#[tokio::test]
async fn the_site_does_not_hide_the_api() {
    let app = with_site();

    assert_eq!(
        app.get("/api/me", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    for path in ["/api", "/api/nothing"] {
        assert_json_404(&app.get(path, None).await);
    }
}

#[tokio::test]
async fn files_outside_the_site_are_out_of_reach() {
    let app = with_site();

    for path in ["/../common/mod.rs", "/%2e%2e/common/mod.rs"] {
        let response = app.get(path, None).await;
        let body = response.body.to_string();
        assert!(!body.contains("TestApp"), "{path}: {body}");
    }
}
