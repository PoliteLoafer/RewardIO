use crate::AppState;
use crate::auth::handlers as auth;
use crate::config::Config;
use crate::hello;
use crate::security::{rate_limit, same_origin};
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, StatusCode, header};
use axum::{
    Router, middleware,
    routing::{get, post, put},
};
use std::net::SocketAddr;
use std::time::Duration;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;

/// Largest request body accepted. Auth requests are a few hundred bytes.
const MAX_BODY_BYTES: usize = 16 * 1024;

/// A request still running after this long is answered 503. It covers the 5 seconds a sign-in
/// may wait for a hashing slot, plus the hash and the database.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Headers on every response. The API serves JSON only, so nothing may be cached, sniffed as
/// another type, framed or allowed to load anything.
const SECURITY_HEADERS: [(header::HeaderName, &str); 5] = [
    (header::CACHE_CONTROL, "no-store"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'none'",
    ),
];

#[derive(Debug)]
pub struct App {
    pub config: Config,
    pub state: AppState,
}

impl App {
    #[must_use]
    pub fn new(config: Config, state: AppState) -> Self {
        Self { config, state }
    }

    pub fn router(&self) -> Router {
        Self::router_from_state(self.state.clone())
    }

    pub fn router_from_state(state: AppState) -> Router {
        // The routes that check a password or create an account cost a hash each, and are what
        // a password-guessing script calls; the ones that send an email could flood mailboxes.
        // They are rate limited per client address.
        let password_routes = Router::new()
            .route("/api/signup", post(auth::signup))
            .route("/api/signin", post(auth::signin))
            .route("/api/me/password", put(auth::change_password))
            .route(
                "/api/me/verification-email",
                post(auth::send_verification_email),
            )
            .route("/api/email/verify", post(auth::verify_email))
            .route("/api/password/forgot", post(auth::forgot_password))
            .route("/api/password/reset", post(auth::reset_password))
            .route_layer(middleware::from_fn_with_state(
                state.clone(),
                rate_limit::limit_password_requests,
            ));

        let router = Router::new()
            .route("/api/hello", get(hello::handlers::hello))
            .route("/api/me", get(auth::me))
            .route("/api/logout", post(auth::logout))
            .route("/api/logout-all", post(auth::logout_all))
            .merge(password_routes)
            .layer(middleware::from_fn(same_origin::reject_cross_site_writes))
            .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
            .layer(TimeoutLayer::with_status_code(
                StatusCode::SERVICE_UNAVAILABLE,
                REQUEST_TIMEOUT,
            ))
            .with_state(state);

        SECURITY_HEADERS
            .into_iter()
            .fold(router, |router, (name, value)| {
                router.layer(SetResponseHeaderLayer::if_not_present(
                    name,
                    HeaderValue::from_static(value),
                ))
            })
    }

    /// Serves the API on `0.0.0.0:<server_port>` until Ctrl+C or SIGTERM, then lets the
    /// requests in flight finish.
    ///
    /// # Errors
    ///
    /// Returns an error if the port cannot be bound or the server fails.
    pub async fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let addr = SocketAddr::from(([0, 0, 0, 0], self.config.server_port));

        tracing::info!(addr = %addr, "listening on server");

        let app = self.router().layer(
            tower_http::trace::TraceLayer::new_for_http()
                .make_span_with(|request: &axum::http::Request<axum::body::Body>| {
                    tracing::span!(
                        tracing::Level::INFO,
                        "request",
                        method = request.method().as_str(),
                        uri = request.uri().path()
                    )
                })
                .on_request(
                    |_request: &axum::http::Request<axum::body::Body>, _span: &tracing::Span| {
                        tracing::info!("started processing request");
                    },
                )
                .on_response(
                    |response: &axum::http::Response<_>,
                     latency: std::time::Duration,
                     _span: &tracing::Span| {
                        let status = response.status();
                        tracing::info!(
                            latency = ?latency,
                            status = %status.as_u16(),
                            "finished processing request"
                        );
                    },
                ),
        );
        let listener = tokio::net::TcpListener::bind(addr).await?;
        // Connection info gives the rate limiter the client address.
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown_signal())
        .await?;
        Ok(())
    }
}

/// Resolves on Ctrl+C or SIGTERM (what `docker stop` sends).
async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %error, "cannot listen for Ctrl+C");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => {
                tracing::error!(error = %error, "cannot listen for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
    tracing::info!("shutting down");
}
