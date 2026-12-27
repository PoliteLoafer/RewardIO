//! Puts the features together into one router.

use crate::http::ApiError;
use crate::security::same_origin;
use crate::state::AppState;
use crate::{auth, frontend};
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use axum::{Router, middleware};
use std::path::Path;
use std::time::Duration;
use tower_http::set_header::SetResponseHeaderLayer;

/// Largest request body accepted. Auth requests are a few hundred bytes.
const MAX_BODY_BYTES: usize = 16 * 1024;

/// A request still running after this long is answered 503. It covers the 5 seconds a sign-in
/// may wait for a hashing slot, plus the hash and the database.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Headers on every response that does not set them itself. The API serves JSON only, so nothing
/// may be cached, sniffed as another type, framed or allowed to load anything.
const SECURITY_HEADERS: [(HeaderName, &str); 5] = [
    (header::CACHE_CONTROL, "no-store"),
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "no-referrer"),
    (
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; frame-ancestors 'none'",
    ),
];

/// Every route of the server: the API under `/api` and, if `frontend` names the directory of the
/// built site, the site everywhere else.
///
/// A new feature adds its own `router()` next to `auth::router`, and gets every layer below.
pub fn router(state: AppState, frontend: Option<&Path>) -> Router {
    let api = Router::new()
        .merge(auth::router(state.auth_rate_limit.clone()))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .with_state(state);

    let site = match frontend {
        Some(dir) => Router::new().fallback_service(frontend::files(dir)),
        None => Router::new().fallback(not_found),
    };

    let router = site
        .nest("/api", api)
        .layer(middleware::from_fn(same_origin::reject_cross_site_writes))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn(limit_duration));

    SECURITY_HEADERS
        .into_iter()
        .fold(router, |router, (name, value)| {
            router.layer(SetResponseHeaderLayer::if_not_present(
                name,
                HeaderValue::from_static(value),
            ))
        })
}

async fn not_found() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Not found")
}

async fn method_not_allowed() -> ApiError {
    ApiError::new(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed")
}

/// Gives up on a request after [`REQUEST_TIMEOUT`]. The handler is dropped where it stands, which
/// is why whatever must happen together is one transaction.
async fn limit_duration(request: Request, next: Next) -> Result<Response, ApiError> {
    tokio::time::timeout(REQUEST_TIMEOUT, next.run(request))
        .await
        .map_err(|_elapsed| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Request took too long"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::routing::get;
    use tower::ServiceExt;

    #[tokio::test(start_paused = true)]
    async fn a_request_that_takes_too_long_is_answered_503() {
        let router = Router::new()
            .route("/stuck", get(std::future::pending::<()>))
            .layer(middleware::from_fn(limit_duration));
        let started = tokio::time::Instant::now();

        let request = Request::builder().uri("/stuck").body(Body::empty());
        let response = router.oneshot(request.unwrap()).await.unwrap();

        assert_eq!(started.elapsed(), REQUEST_TIMEOUT);
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), 1024).await;
        assert_eq!(body.unwrap(), r#"{"error":"Request took too long"}"#);
    }
}
