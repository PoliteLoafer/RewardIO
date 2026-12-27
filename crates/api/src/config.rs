use rewardio_core::auth::SessionPolicy;
use rewardio_infra::auth::{MailSettings, Pepper};
use serde::Deserialize;
use std::fmt;
use std::path::PathBuf;

/// Runtime settings, read from defaults, `.env` and the environment.
#[derive(Deserialize, Clone)]
pub struct Config {
    pub server_port: u16,
    pub log_level: String,
    pub log_to_file: bool,
    pub log_to_console: bool,
    pub log_dir: String,
    pub postgres_url: String,
    pub db_connect_max_retries: u32,
    pub db_connect_retry_delay_secs: u64,
    pub db_acquire_timeout_secs: u64,
    /// The password pepper, `<id>:<base64 secret>`. Required; see [`Config::peppers`].
    pub password_pepper: String,
    /// The pepper before the last rotation, in the same form, or empty.
    pub password_pepper_previous: String,
    pub auth_cookie_secure: bool,
    pub session_idle_timeout_secs: u64,
    pub session_absolute_timeout_secs: u64,
    /// How many reverse proxies in front of the server append to `X-Forwarded-For`. 0 means
    /// clients connect directly, and the header is ignored (anyone can send it).
    pub trusted_proxy_hops: usize,
    /// Where emails go out through; see [`MailSettings::smtp_url`]. Holds the SMTP password.
    pub smtp_url: String,
    /// The `From` of the emails, e.g. `RewardIO <no-reply@example.com>`.
    pub mail_from: String,
    /// The address of the site that emailed links open.
    pub public_url: String,
    /// The directory of the built frontend (`npm run build`) to serve next to the API, or empty to
    /// serve only the API; see [`Config::frontend`].
    pub frontend_dir: String,
}

// Written by hand so the peppers and the database and SMTP passwords never reach logs
// (M-PUBLIC-DEBUG).
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("server_port", &self.server_port)
            .field("log_level", &self.log_level)
            .field("log_to_file", &self.log_to_file)
            .field("log_to_console", &self.log_to_console)
            .field("log_dir", &self.log_dir)
            .field("postgres_url", &"<redacted>")
            .field("db_connect_max_retries", &self.db_connect_max_retries)
            .field(
                "db_connect_retry_delay_secs",
                &self.db_connect_retry_delay_secs,
            )
            .field("db_acquire_timeout_secs", &self.db_acquire_timeout_secs)
            .field("password_pepper", &"<redacted>")
            .field("password_pepper_previous", &"<redacted>")
            .field("auth_cookie_secure", &self.auth_cookie_secure)
            .field("session_idle_timeout_secs", &self.session_idle_timeout_secs)
            .field(
                "session_absolute_timeout_secs",
                &self.session_absolute_timeout_secs,
            )
            .field("trusted_proxy_hops", &self.trusted_proxy_hops)
            .field("smtp_url", &"<redacted>")
            .field("mail_from", &self.mail_from)
            .field("public_url", &self.public_url)
            .field("frontend_dir", &self.frontend_dir)
            .finish()
    }
}

impl Config {
    /// Loads the configuration; `REWARDIO__*` variables override unprefixed ones.
    ///
    /// A `.env` file in the working directory is read first if there is one.
    ///
    /// # Errors
    ///
    /// Returns an error if a variable cannot be parsed into its field's type.
    pub fn from_env() -> Result<Self, config::ConfigError> {
        // `.env` is optional: in Docker the variables come from the environment.
        let _ = dotenvy::dotenv();
        Self::load(None)
    }

    /// Reads the variables from `vars` instead of the process environment when given (tests).
    pub(crate) fn load(
        vars: Option<config::Map<String, String>>,
    ) -> Result<Self, config::ConfigError> {
        config::Config::builder()
            .set_default("server_port", 3000)?
            .set_default("log_level", "info")?
            .set_default("log_to_file", false)?
            .set_default("log_to_console", true)?
            .set_default("log_dir", "logs/back_logs")?
            .set_default(
                "postgres_url",
                "postgres://rewardio:rewardio@localhost:5432/rewardio",
            )?
            .set_default("db_connect_max_retries", 10)?
            .set_default("db_connect_retry_delay_secs", 2)?
            .set_default("db_acquire_timeout_secs", 5)?
            // No default pepper: a value known from the source code would protect nothing.
            .set_default("password_pepper", "")?
            .set_default("password_pepper_previous", "")?
            .set_default("auth_cookie_secure", true)?
            // 30 minutes idle, 12 hours at most (OWASP Session Management Cheat Sheet).
            .set_default("session_idle_timeout_secs", 30 * 60)?
            .set_default("session_absolute_timeout_secs", 12 * 60 * 60)?
            .set_default("trusted_proxy_hops", 0)?
            // Mailpit, the local mail catcher that `docker-compose.yml` runs: nothing reaches a
            // real mailbox until these point to a mail service and the site's real address.
            .set_default("smtp_url", "smtp://localhost:1025")?
            .set_default("mail_from", "RewardIO <no-reply@rewardio.localhost>")?
            .set_default("public_url", "http://localhost:5173")?
            // In development the Vite dev server serves the frontend.
            .set_default("frontend_dir", "")?
            .add_source(config::Environment::default().source(vars.clone()))
            .add_source(
                config::Environment::with_prefix("REWARDIO")
                    .separator("__")
                    .source(vars),
            )
            .build()?
            .try_deserialize()
    }

    /// The current pepper and, during a rotation, the previous one.
    ///
    /// # Errors
    ///
    /// Returns a message if the current pepper is missing or either one is malformed. The
    /// server must not start then: hashes made without the pepper would be weaker for good.
    pub fn peppers(&self) -> Result<(Pepper, Option<Pepper>), String> {
        if self.password_pepper.trim().is_empty() {
            return Err("REWARDIO__PASSWORD_PEPPER is not set; create one with: \
                 echo \"v1:$(openssl rand -base64 32)\""
                .to_string());
        }
        let current = Pepper::parse(&self.password_pepper)
            .map_err(|error| format!("REWARDIO__PASSWORD_PEPPER: {error}"))?;

        let previous = if self.password_pepper_previous.trim().is_empty() {
            None
        } else {
            Some(
                Pepper::parse(&self.password_pepper_previous)
                    .map_err(|error| format!("REWARDIO__PASSWORD_PEPPER_PREVIOUS: {error}"))?,
            )
        };
        Ok((current, previous))
    }

    #[must_use]
    pub fn mail_settings(&self) -> MailSettings {
        MailSettings {
            smtp_url: self.smtp_url.clone(),
            from: self.mail_from.clone(),
            public_url: self.public_url.clone(),
        }
    }

    /// Where the built frontend is, if this server is to serve it.
    ///
    /// # Errors
    ///
    /// Returns a message if the directory has no `index.html`: the site would answer every page
    /// with 404.
    pub fn frontend(&self) -> Result<Option<PathBuf>, String> {
        if self.frontend_dir.trim().is_empty() {
            return Ok(None);
        }
        let dir = PathBuf::from(&self.frontend_dir);
        if dir.join("index.html").is_file() {
            Ok(Some(dir))
        } else {
            Err(format!(
                "FRONTEND_DIR has no index.html: {}",
                self.frontend_dir
            ))
        }
    }

    /// # Errors
    ///
    /// Returns a message if the session timeouts are out of range or contradict each other.
    pub fn session_policy(&self) -> Result<SessionPolicy, String> {
        SessionPolicy::from_secs(
            self.session_idle_timeout_secs,
            self.session_absolute_timeout_secs,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 32 bytes of 0x01, in base64.
    const SECRET: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

    fn load(vars: &[(&str, &str)]) -> Config {
        // A fixed variable map instead of `env::set_var`, which races with parallel tests.
        let vars = vars
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        Config::load(Some(vars)).unwrap()
    }

    #[test]
    fn defaults() {
        let config = load(&[]);

        assert_eq!(config.server_port, 3000);
        assert!(config.auth_cookie_secure);
        assert_eq!(config.session_idle_timeout_secs, 1800);
        assert_eq!(config.session_absolute_timeout_secs, 43_200);
        assert_eq!(config.trusted_proxy_hops, 0);
        assert_eq!(config.smtp_url, "smtp://localhost:1025");
        assert_eq!(config.public_url, "http://localhost:5173");
    }

    #[test]
    fn prefixed_variables_override_plain_ones() {
        let config = load(&[
            ("SERVER_PORT", "4000"),
            ("REWARDIO__SERVER_PORT", "5000"),
            ("LOG_LEVEL", "debug"),
        ]);

        assert_eq!(config.server_port, 5000);
        assert_eq!(config.log_level, "debug");
    }

    #[test]
    fn the_server_refuses_to_start_without_a_pepper() {
        let error = load(&[]).peppers().unwrap_err();

        assert!(
            error.starts_with("REWARDIO__PASSWORD_PEPPER is not set"),
            "{error}"
        );
    }

    #[test]
    fn peppers_are_parsed() {
        let current = format!("v2:{SECRET}");
        let previous = format!("v1:{SECRET}");

        let config = load(&[
            ("REWARDIO__PASSWORD_PEPPER", current.as_str()),
            ("REWARDIO__PASSWORD_PEPPER_PREVIOUS", previous.as_str()),
        ]);
        let (_, previous) = config.peppers().unwrap();
        assert!(previous.is_some());

        let malformed = load(&[("REWARDIO__PASSWORD_PEPPER", "v1:short")]);
        assert_eq!(
            malformed.peppers().unwrap_err(),
            "REWARDIO__PASSWORD_PEPPER: a pepper secret must be base64"
        );
    }

    #[test]
    fn contradictory_session_timeouts_are_refused() {
        let config = load(&[
            ("SESSION_IDLE_TIMEOUT_SECS", "7200"),
            ("SESSION_ABSOLUTE_TIMEOUT_SECS", "3600"),
        ]);

        config.session_policy().unwrap_err();
    }

    #[test]
    fn the_frontend_is_served_only_from_a_built_directory() {
        assert_eq!(load(&[]).frontend(), Ok(None));

        let missing = load(&[("FRONTEND_DIR", "no/such/directory")]);
        assert_eq!(
            missing.frontend().unwrap_err(),
            "FRONTEND_DIR has no index.html: no/such/directory"
        );
    }

    #[test]
    fn debug_hides_secrets() {
        let pepper = format!("v1:{SECRET}");
        let config = load(&[
            ("REWARDIO__PASSWORD_PEPPER", pepper.as_str()),
            ("REWARDIO__PASSWORD_PEPPER_PREVIOUS", pepper.as_str()),
            (
                "POSTGRES_URL",
                "postgres://rewardio:db-password@db:5432/rewardio",
            ),
            ("SMTP_URL", "smtps://rewardio:smtp-password@mail.example"),
        ]);

        let debug = format!("{config:?}");

        assert!(!debug.contains(SECRET), "pepper leaked: {debug}");
        assert!(!debug.contains("db-password"), "password leaked: {debug}");
        assert!(!debug.contains("smtp-password"), "password leaked: {debug}");
        assert!(debug.contains("server_port: 3000"));
    }
}
