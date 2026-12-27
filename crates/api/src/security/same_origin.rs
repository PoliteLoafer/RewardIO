use crate::http::ApiError;
use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;

/// Refuses state-changing requests (POST, PUT, ...) that a browser sends from another site.
///
/// This stops cross-site request forgery. `SameSite=Strict` already keeps the session cookie off
/// such requests; this check also covers requests without a cookie, such as a forged sign-in.
///
/// Browsers say where a request comes from in `Sec-Fetch-Site` (Fetch Metadata, in every current
/// browser); older ones send `Origin`, compared with `Host`. Clients that are not browsers send
/// neither and are not affected: forgery needs a victim's browser.
///
/// Browsers leave `Sec-Fetch-Site` out over plain HTTP (except on localhost), so a proxy in front of
/// the server has to pass the `Host` it received on, not its own upstream's.
///
/// # Errors
///
/// Answers 403 to a write from another site.
pub async fn reject_cross_site_writes(request: Request, next: Next) -> Result<Response, ApiError> {
    if request.method().is_safe() || is_same_origin(request.headers()) {
        Ok(next.run(request).await)
    } else {
        tracing::warn!(method = %request.method(), path = request.uri().path(), "cross-site request rejected");
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Cross-site request rejected",
        ))
    }
}

fn is_same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site") {
        // "none": typed into the address bar or opened from a bookmark.
        return matches!(site.as_bytes(), b"same-origin" | b"none");
    }

    match (headers.get(header::ORIGIN), headers.get(header::HOST)) {
        (None, _) => true,
        (Some(origin), Some(host)) => {
            let origin_host = origin
                .to_str()
                .ok()
                .and_then(|origin| origin.split_once("://"))
                .map(|(_scheme, host)| host);
            let host = host.to_str().ok();
            origin_host.is_some()
                && origin_host.map(str::to_ascii_lowercase) == host.map(str::to_ascii_lowercase)
        }
        (Some(_), None) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn fetch_metadata_decides_when_present() {
        assert!(is_same_origin(&headers(&[(
            "sec-fetch-site",
            "same-origin"
        )])));
        assert!(is_same_origin(&headers(&[("sec-fetch-site", "none")])));
        assert!(!is_same_origin(&headers(&[(
            "sec-fetch-site",
            "cross-site"
        )])));
        // A sibling subdomain is another origin.
        assert!(!is_same_origin(&headers(&[(
            "sec-fetch-site",
            "same-site"
        )])));
    }

    #[test]
    fn origin_must_match_host_without_fetch_metadata() {
        assert!(is_same_origin(&headers(&[
            ("origin", "https://App.Example.com"),
            ("host", "app.example.com"),
        ])));
        assert!(!is_same_origin(&headers(&[
            ("origin", "https://evil.example"),
            ("host", "app.example.com"),
        ])));
        assert!(!is_same_origin(&headers(&[
            ("origin", "null"),
            ("host", "app.example.com"),
        ])));
    }

    #[test]
    fn requests_without_browser_headers_pass() {
        assert!(is_same_origin(&HeaderMap::new()));
    }
}
