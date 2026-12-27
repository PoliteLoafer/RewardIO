use crate::auth::cookie::SessionCookie;
use crate::security::rate_limit::RateLimit;
use rewardio_core::auth::AuthService;
use std::sync::Arc;
use tokio_util::task::TaskTracker;

/// What the handlers share.
#[derive(Clone, Debug)]
pub struct AppState {
    pub auth: Arc<AuthService>,
    pub session_cookie: SessionCookie,
    /// Limits the requests that check a password, create an account, send an email or use an
    /// emailed link, per client address.
    pub auth_rate_limit: RateLimit,
    /// Work that goes on after the response. The server waits for it when it shuts down.
    pub background: TaskTracker,
}
