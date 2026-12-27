//! The router of `main.rs`, with the in-memory store, a cheap Argon2 cost and a clock that the tests
//! move.

#![expect(
    clippy::unwrap_used,
    reason = "test support: a failed unwrap fails the test that caused it"
)]

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use rewardio_api::auth::cookie::SessionCookie;
use rewardio_api::security::client_ip::ClientIp;
use rewardio_api::security::rate_limit::RateLimit;
use rewardio_api::{AppState, app};
use rewardio_core::auth::{
    AuthAdapters, AuthPolicies, AuthService, LinkPurpose, SessionPolicy, UserStatus,
};
use rewardio_infra::auth::{Argon2Hasher, HashCost, Pepper};
use rewardio_testing::{ManualClock, MemoryAuthStore, RecordingMailer};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use time::OffsetDateTime;
use tokio_util::task::TaskTracker;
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
    /// The built site to serve next to the API.
    pub frontend: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cookie_secure: false,
            requests_per_minute: 1000,
            trusted_proxy_hops: 0,
            frontend: None,
        }
    }
}

pub struct TestApp {
    router: Router,
    auth: Arc<AuthService>,
    background: TaskTracker,
    pub store: Arc<MemoryAuthStore>,
    pub mailer: Arc<RecordingMailer>,
    pub clock: Arc<ManualClock>,
}

impl TestApp {
    pub fn new() -> Self {
        Self::with(&Settings::default())
    }

    pub fn with(settings: &Settings) -> Self {
        let store = Arc::new(MemoryAuthStore::default());
        let mailer = Arc::new(RecordingMailer::default());
        let clock = Arc::new(ManualClock::starting_at(
            OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap(),
        ));
        let cost = HashCost {
            memory_kib: 64,
            iterations: 1,
        };
        let hasher = Argon2Hasher::new(Pepper::parse(PEPPER).unwrap(), None, cost, 4).unwrap();
        let auth = Arc::new(AuthService::new(
            AuthAdapters {
                store: Arc::<MemoryAuthStore>::clone(&store),
                hasher: Arc::new(hasher),
                mailer: Arc::<RecordingMailer>::clone(&mailer),
                clock: Arc::<ManualClock>::clone(&clock),
            },
            AuthPolicies::new(SessionPolicy::from_secs(1800, 43_200).unwrap()),
        ));
        let background = TaskTracker::new();
        let state = AppState {
            auth: Arc::clone(&auth),
            session_cookie: SessionCookie::new(settings.cookie_secure, SESSION_SECS),
            auth_rate_limit: RateLimit::per_minute(
                settings.requests_per_minute,
                ClientIp::new(settings.trusted_proxy_hops),
            ),
            background: background.clone(),
        };
        Self {
            router: app::router(state, settings.frontend.as_deref()),
            auth,
            background,
            store,
            mailer,
            clock,
        }
    }

    /// Finishes what the requests left to do in the background and sends the queued emails.
    pub async fn deliver_emails(&self) {
        self.background.close();
        self.background.wait().await;
        self.background.reopen();
        while self.auth.deliver_next_email().await.unwrap() {}
    }

    /// The token of the last email for `purpose` to `<login>@example.com`.
    pub async fn emailed_token(&self, login: &str, purpose: LinkPurpose) -> String {
        self.deliver_emails().await;
        self.mailer
            .last(&format!("{login}@example.com"), purpose)
            .unwrap_or_else(|| panic!("no {purpose:?} email for {login}"))
            .token
    }

    /// Blocks the account, as an administrator would.
    pub fn block(&self, login: &str) {
        let id = self.store.account(login).unwrap().user.id;
        self.store
            .edit_account(id, |account| account.user.status = UserStatus::Blocked);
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
