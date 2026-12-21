#[expect(dead_code, reason = "this file needs only part of the shared test app")]
mod common;

use async_trait::async_trait;
use axum::http::StatusCode;
use common::{Settings, TestApp};
use rewardio_core::{Message, MessageService, RepositoryError};
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
async fn hello_returns_the_message() {
    let app = TestApp::new();

    let response = app.get("/api/hello", None).await;

    assert_eq!(response.status, StatusCode::OK);
    assert_eq!(
        response.body,
        json!({ "message": "Hello from Axum Workspace!" })
    );
}

#[derive(Debug)]
struct BrokenMessages;

#[async_trait]
impl MessageService for BrokenMessages {
    async fn get_hello_message(&self) -> Result<Message, RepositoryError> {
        Err(RepositoryError::NotFound(
            "hello_messages table is empty".to_string(),
        ))
    }
}

#[tokio::test]
async fn hello_failures_do_not_leak_details() {
    let app = TestApp::with(Settings {
        message_service: Some(Arc::new(BrokenMessages)),
        ..Settings::default()
    });

    let response = app.get("/api/hello", None).await;

    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.body, json!({ "error": "Internal server error" }));
}
