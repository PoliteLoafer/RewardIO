//! Serves the built frontend from the API's own origin, so the session cookie and the cross-site
//! check work without CORS. In development the Vite dev server does this instead.

use axum::Router;
use axum::http::{HeaderValue, Response, header};
use std::path::Path;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

/// Pages load only what comes with them, so an injected script or a leaked link token has nowhere
/// to go. `data:` is for the small images Vite puts into the CSS.
const PAGE_POLICY: &str = "default-src 'self'; img-src 'self' data:; object-src 'none'; \
     base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// The files in `dir`. A path that is no file gets `index.html`, because the app has routes of its
/// own, such as `/reset-password`.
pub fn files(dir: &Path) -> Router {
    // Vite puts a hash of the content into the names of these files, so a name never changes its
    // content. A missing one is a 404 and not kept.
    let assets = Router::new()
        .fallback_service(ServeDir::new(dir.join("assets")))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            |response: &Response<_>| {
                response
                    .status()
                    .is_success()
                    .then(|| HeaderValue::from_static("public, max-age=31536000, immutable"))
            },
        ));
    // `index.html` names the current assets, so browsers ask for it every time.
    let pages = Router::new()
        .fallback_service(ServeDir::new(dir).fallback(ServeFile::new(dir.join("index.html"))))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache"),
        ));

    pages
        .nest_service("/assets", assets)
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(PAGE_POLICY),
        ))
}
