use axum::http::{HeaderMap, HeaderValue, header};
use rewardio_core::auth::SecretToken;

/// The cookie name over HTTPS. With the `__Host-` prefix, browsers accept the cookie only if it is
/// `Secure`, has `Path=/` and no `Domain`, so another subdomain cannot set or replace it
/// (RFC 6265bis, section 4.1.3.2).
const SECURE_NAME: &str = "__Host-rewardio_session";
/// The cookie name over plain HTTP (local development), where the prefix is not allowed.
const PLAIN_NAME: &str = "rewardio_session";

/// Builds and reads the session cookie. Only this type writes it.
///
/// The cookie is `HttpOnly` (no JavaScript access), `SameSite=Strict` (not sent with requests
/// from other sites) and, unless `secure` is off for local HTTP, `Secure`.
#[derive(Clone, Debug)]
pub struct SessionCookie {
    secure: bool,
    max_age_secs: i64,
}

impl SessionCookie {
    /// `max_age_secs` should be the absolute session timeout: the browser then drops the cookie
    /// when the server would refuse it anyway.
    #[must_use]
    pub fn new(secure: bool, max_age_secs: i64) -> Self {
        Self {
            secure,
            max_age_secs,
        }
    }

    /// The `Set-Cookie` value that stores `token`.
    ///
    /// # Panics
    ///
    /// Never in practice: the name is a constant and the token is base64url, so the value is
    /// always a valid header.
    #[must_use]
    pub fn set(&self, token: &SecretToken) -> HeaderValue {
        self.header(&token.encode(), self.max_age_secs)
    }

    /// The `Set-Cookie` value that deletes the cookie.
    ///
    /// # Panics
    ///
    /// Never in practice: the value is built from constants.
    #[must_use]
    pub fn clear(&self) -> HeaderValue {
        self.header("", 0)
    }

    /// The token from the request's `Cookie` headers, if the session cookie is there.
    #[must_use]
    pub fn read(&self, headers: &HeaderMap) -> Option<String> {
        let prefix = format!("{}=", self.name());
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .map(str::trim)
            .find_map(|pair| pair.strip_prefix(&prefix))
            .map(ToOwned::to_owned)
    }

    fn name(&self) -> &'static str {
        if self.secure { SECURE_NAME } else { PLAIN_NAME }
    }

    fn header(&self, value: &str, max_age_secs: i64) -> HeaderValue {
        let secure = if self.secure { "; Secure" } else { "" };
        let cookie = format!(
            "{}={value}; Path=/; Max-Age={max_age_secs}; HttpOnly; SameSite=Strict{secure}",
            self.name()
        );
        HeaderValue::try_from(cookie).expect("session cookie is printable ASCII")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookies(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, HeaderValue::from_static(value));
        headers
    }

    #[test]
    fn secure_cookie_uses_the_host_prefix() {
        let token = SecretToken::generate().unwrap();

        let value = SessionCookie::new(true, 3600).set(&token);

        assert_eq!(
            value.to_str().unwrap(),
            format!(
                "__Host-rewardio_session={}; Path=/; Max-Age=3600; HttpOnly; SameSite=Strict; Secure",
                token.encode()
            )
        );
    }

    #[test]
    fn clearing_expires_the_cookie_at_once() {
        let value = SessionCookie::new(false, 3600).clear();

        assert_eq!(
            value.to_str().unwrap(),
            "rewardio_session=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict"
        );
    }

    #[test]
    fn reads_only_its_own_cookie() {
        let cookie = SessionCookie::new(false, 3600);

        assert_eq!(
            cookie.read(&cookies("theme=dark; rewardio_session=abc; other=1")),
            Some("abc".to_string())
        );
        assert_eq!(cookie.read(&cookies("xrewardio_session=abc")), None);
        // Over HTTPS a cookie without the prefix may have been planted; it is not read.
        assert_eq!(
            SessionCookie::new(true, 3600).read(&cookies("rewardio_session=abc")),
            None
        );
    }
}
