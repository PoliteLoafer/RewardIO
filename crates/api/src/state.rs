use crate::auth::cookie::SessionCookie;
use crate::security::client_ip::ClientIp;
use crate::security::rate_limit::RateLimiter;
use rewardio_core::{AuthService, MessageService};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct AppState {
    pub message_service: Arc<dyn MessageService>,
    pub auth_service: Arc<dyn AuthService>,
    pub session_cookie: SessionCookie,
    /// Limits the requests that check a password, create an account, send an email or use an
    /// emailed link, per client address.
    pub password_rate_limit: Arc<RateLimiter>,
    pub client_ip: ClientIp,
}
