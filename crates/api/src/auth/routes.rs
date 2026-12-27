use super::handlers;
use crate::security::rate_limit::{RateLimit, limit_requests};
use crate::state::AppState;
use axum::routing::{get, post, put};
use axum::{Router, middleware};

/// The routes of the feature, relative to `/api`.
pub fn router(limit: RateLimit) -> Router<AppState> {
    // The routes that check a password or create an account cost a hash each, and are what a
    // password-guessing script calls; the ones that send an email could flood mailboxes.
    let limited = Router::new()
        .route("/signup", post(handlers::signup))
        .route("/signin", post(handlers::signin))
        .route("/me/password", put(handlers::change_password))
        .route(
            "/me/verification-email",
            post(handlers::send_verification_email),
        )
        .route("/email/verify", post(handlers::verify_email))
        .route("/password/forgot", post(handlers::forgot_password))
        .route("/password/reset", post(handlers::reset_password))
        .route_layer(middleware::from_fn_with_state(limit, limit_requests));

    Router::new()
        .route("/me", get(handlers::me))
        .route("/logout", post(handlers::logout))
        .route("/logout-all", post(handlers::logout_all))
        .merge(limited)
}
