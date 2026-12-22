//! A router wired like `main.rs`, but with in-memory repositories and a cheap Argon2 cost.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a failed unwrap fails the test that caused it"
)]

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use rewardio_api::auth::cookie::SessionCookie;
use rewardio_api::security::client_ip::ClientIp;
use rewardio_api::security::rate_limit::RateLimiter;
use rewardio_api::{App, AppState};
use rewardio_core::{
    AuthServiceImpl, EmailLinkPolicy, LinkPurpose, LockoutPolicy, Message, MessageService,
    RepositoryError, SessionPolicy, SystemClock, UserRepository,
};
use rewardio_infra::memory::{
    InMemoryEmailLinkRepository, InMemoryLoginAttemptRepository, InMemorySessionRepository,
    InMemoryUserRepository, RecordingMailer,
};
use rewardio_infra::{Argon2Hasher, HashCost, Pepper};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

pub const PASSWORD: &str = "correct horse battery staple";
/// The absolute session timeout of the test app, and so the cookie's `Max-Age`.
pub const SESSION_SECS: i64 = 43_200;
/// 32 bytes of 0x01, in base64.
const PEPPER: &str = "t1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

pub struct Settings {
    pub cookie_secure: bool,
    pub requests_per_minute: u32,
    pub trusted_proxy_hops: usize,
    pub email_link_policy: EmailLinkPolicy,
    /// Replaces the in-memory user repository, e.g. with one that fails.
    pub users: Option<Arc<dyn UserRepository>>,
    pub message_service: Option<Arc<dyn MessageService>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cookie_secure: false,
            requests_per_minute: 1000,
            trusted_proxy_hops: 0,
            email_link_policy: EmailLinkPolicy::DEFAULT,
            users: None,
            message_service: None,
        }
    }
}

#[derive(Debug)]
struct StaticMessage;

#[async_trait]
impl MessageService for StaticMessage {
    async fn get_hello_message(&self) -> Result<Message, RepositoryError> {
        Ok(Message {
            message: "Hello from Axum Workspace!".to_string(),
        })
    }
}

pub struct TestApp {
    router: Router,
    pub users: Arc<InMemoryUserRepository>,
    pub mailer: Arc<RecordingMailer>,
}

impl TestApp {
    pub fn new() -> Self {
        Self::with(Settings::default())
    }

    pub fn with(settings: Settings) -> Self {
        let users = Arc::new(InMemoryUserRepository::default());
        let mailer = Arc::new(RecordingMailer::default());
        let hasher = Argon2Hasher::new(
            Pepper::parse(PEPPER).unwrap(),
            None,
            HashCost {
                memory_kib: 64,
                iterations: 1,
            },
            4,
        )
        .unwrap();
        let auth_service = AuthServiceImpl {
            users: settings
                .users
                .unwrap_or_else(|| Arc::clone(&users) as Arc<dyn UserRepository>),
            sessions: Arc::new(InMemorySessionRepository::default()),
            login_attempts: Arc::new(InMemoryLoginAttemptRepository::default()),
            email_links: Arc::new(InMemoryEmailLinkRepository::default()),
            hasher: Arc::new(hasher),
            mailer: Arc::clone(&mailer) as Arc<dyn rewardio_core::Mailer>,
            clock: Arc::new(SystemClock),
            session_policy: SessionPolicy::from_secs(1800, 43_200).unwrap(),
            lockout_policy: LockoutPolicy::DEFAULT,
            email_link_policy: settings.email_link_policy,
        };
        let state = AppState {
            message_service: settings
                .message_service
                .unwrap_or_else(|| Arc::new(StaticMessage)),
            auth_service: Arc::new(auth_service),
            session_cookie: SessionCookie::new(settings.cookie_secure, SESSION_SECS),
            password_rate_limit: Arc::new(RateLimiter::new(
                settings.requests_per_minute,
                Duration::from_mins(1),
            )),
            client_ip: ClientIp::new(settings.trusted_proxy_hops),
        };
        Self {
            router: App::router_from_state(state),
            users,
            mailer,
        }
    }

    /// The token of the last email for `purpose` sent to `<login>@example.com`.
    pub fn emailed_token(&self, login: &str, purpose: LinkPurpose) -> String {
        self.mailer
            .last_token(&format!("{login}@example.com"), purpose)
            .unwrap_or_else(|| panic!("no {purpose:?} email for {login}"))
    }

    pub async fn send(&self, request: Request<Body>) -> TestResponse {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        TestResponse {
            status,
            headers,
            body,
        }
    }

    pub async fn get(&self, uri: &str, cookie: Option<&str>) -> TestResponse {
        self.send(request("GET", uri, cookie, Body::empty())).await
    }

    pub async fn post(&self, uri: &str, body: Value, cookie: Option<&str>) -> TestResponse {
        self.send(json_request("POST", uri, &body, cookie)).await
    }

    pub async fn put(&self, uri: &str, body: Value, cookie: Option<&str>) -> TestResponse {
        self.send(json_request("PUT", uri, &body, cookie)).await
    }

    /// Creates `login` with [`PASSWORD`] and the email `<login>@example.com`.
    pub async fn sign_up(&self, login: &str) -> TestResponse {
        let body = json!({
            "login": login,
            "password": PASSWORD,
            "name": "Alice Smith",
            "email": format!("{login}@example.com"),
        });
        self.post("/api/signup", body, None).await
    }

    pub async fn sign_in(&self, login: &str, password: &str) -> TestResponse {
        let body = json!({ "login": login, "password": password });
        self.post("/api/signin", body, None).await
    }

    /// Signs `login` up and in, and returns the cookie to send.
    pub async fn signed_in(&self, login: &str) -> String {
        assert_eq!(self.sign_up(login).await.status, StatusCode::CREATED);
        let response = self.sign_in(login, PASSWORD).await;
        assert_eq!(response.status, StatusCode::OK);
        response.cookie()
    }
}

pub fn request(method: &str, uri: &str, cookie: Option<&str>, body: Body) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(header::COOKIE, cookie);
    }
    builder.body(body).unwrap()
}

pub fn json_request(method: &str, uri: &str, body: &Value, cookie: Option<&str>) -> Request<Body> {
    let mut request = request(method, uri, cookie, Body::from(body.to_string()));
    request
        .headers_mut()
        .insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    request
}

pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl TestResponse {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("no {name} header"))
            .to_str()
            .unwrap()
    }

    /// The `name=value` part of `Set-Cookie`, as a browser would send it back.
    pub fn cookie(&self) -> String {
        let set_cookie = self.header("set-cookie");
        set_cookie.split(';').next().unwrap().to_string()
    }
}
