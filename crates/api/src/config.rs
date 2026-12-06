use serde::Deserialize;
use std::fmt;

/// Runtime settings, read from defaults, `.env` and the environment.
#[derive(Deserialize, Clone)]
pub struct Config {
    pub server_port: u16,
    pub log_level: String,
    pub log_to_file: bool,
    pub log_to_console: bool,
    pub log_dir: String,
    pub database_path: String,
    pub auth_secret: String,
    pub auth_cookie_secure: bool,
    pub auth_session_ttl_secs: u64,
    pub postgres_url: String,
    pub db_connect_max_retries: u32,
    pub db_connect_retry_delay_secs: u64,
    pub db_acquire_timeout_secs: u64,
}

// Written by hand so the auth secret and the database password never reach logs (M-PUBLIC-DEBUG).
impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("server_port", &self.server_port)
            .field("log_level", &self.log_level)
            .field("log_to_file", &self.log_to_file)
            .field("log_to_console", &self.log_to_console)
            .field("log_dir", &self.log_dir)
            .field("database_path", &self.database_path)
            .field("auth_secret", &"<redacted>")
            .field("auth_cookie_secure", &self.auth_cookie_secure)
            .field("auth_session_ttl_secs", &self.auth_session_ttl_secs)
            .field("postgres_url", &"<redacted>")
            .field("db_connect_max_retries", &self.db_connect_max_retries)
            .field(
                "db_connect_retry_delay_secs",
                &self.db_connect_retry_delay_secs,
            )
            .field("db_acquire_timeout_secs", &self.db_acquire_timeout_secs)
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

        let builder = config::Config::builder()
            .set_default("server_port", 3000)?
            .set_default("log_level", "info")?
            .set_default("log_to_file", false)?
            .set_default("log_to_console", true)?
            .set_default("log_dir", "logs/back_logs")?
            .set_default("database_path", "users.json")?
            .set_default("auth_secret", "dev-only-change-me")?
            .set_default("auth_cookie_secure", true)?
            .set_default("auth_session_ttl_secs", 3600)?
            .set_default(
                "postgres_url",
                "postgres://rewardio:rewardio@localhost:5432/rewardio",
            )?
            .set_default("db_connect_max_retries", 10)?
            .set_default("db_connect_retry_delay_secs", 2)?
            .set_default("db_acquire_timeout_secs", 5)?
            .add_source(config::Environment::default())
            .add_source(config::Environment::with_prefix("REWARDIO").separator("__"));

        builder.build()?.try_deserialize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_defaults() {
        let builder = config::Config::builder()
            .set_default("server_port", 3000)
            .unwrap()
            .set_default("log_level", "info")
            .unwrap()
            .set_default("log_to_file", false)
            .unwrap()
            .set_default("log_to_console", true)
            .unwrap()
            .set_default("log_dir", "logs/back_logs")
            .unwrap()
            .set_default("database_path", "users.json")
            .unwrap()
            .set_default("auth_secret", "dev-only-change-me")
            .unwrap()
            .set_default("auth_cookie_secure", true)
            .unwrap()
            .set_default("auth_session_ttl_secs", 3600)
            .unwrap()
            .set_default(
                "postgres_url",
                "postgres://rewardio:rewardio@localhost:5432/rewardio",
            )
            .unwrap()
            .set_default("db_connect_max_retries", 10)
            .unwrap()
            .set_default("db_connect_retry_delay_secs", 2)
            .unwrap()
            .set_default("db_acquire_timeout_secs", 5)
            .unwrap();

        let config: Config = builder.build().unwrap().try_deserialize().unwrap();
        assert_eq!(config.server_port, 3000);
        assert_eq!(config.log_level, "info");
    }

    #[test]
    fn test_config_override() {
        // A fixed variable map instead of `env::set_var`, which races with parallel tests.
        let vars = config::Map::from([
            ("REWARDIO_TEST__SERVER_PORT".to_string(), "4000".to_string()),
            ("REWARDIO_TEST__LOG_LEVEL".to_string(), "debug".to_string()),
        ]);

        let builder = config::Config::builder()
            .set_default("server_port", 3000)
            .unwrap()
            .set_default("log_level", "info")
            .unwrap()
            .set_default("log_to_file", false)
            .unwrap()
            .set_default("log_to_console", true)
            .unwrap()
            .set_default("log_dir", "logs/back_logs")
            .unwrap()
            .set_default("database_path", "users.json")
            .unwrap()
            .set_default("auth_secret", "dev-only-change-me")
            .unwrap()
            .set_default("auth_cookie_secure", true)
            .unwrap()
            .set_default("auth_session_ttl_secs", 3600)
            .unwrap()
            .set_default(
                "postgres_url",
                "postgres://rewardio:rewardio@localhost:5432/rewardio",
            )
            .unwrap()
            .set_default("db_connect_max_retries", 10)
            .unwrap()
            .set_default("db_connect_retry_delay_secs", 2)
            .unwrap()
            .set_default("db_acquire_timeout_secs", 5)
            .unwrap()
            .add_source(
                config::Environment::with_prefix("REWARDIO_TEST")
                    .separator("__")
                    .source(Some(vars)),
            );

        let config: Config = builder.build().unwrap().try_deserialize().unwrap();

        assert_eq!(config.server_port, 4000);
        assert_eq!(config.log_level, "debug");
    }

    #[test]
    fn debug_hides_secrets() {
        let config = Config {
            server_port: 3000,
            log_level: "info".to_string(),
            log_to_file: false,
            log_to_console: true,
            log_dir: "logs".to_string(),
            database_path: "users.json".to_string(),
            auth_secret: "jwt-signing-secret".to_string(),
            auth_cookie_secure: true,
            auth_session_ttl_secs: 3600,
            postgres_url: "postgres://rewardio:db-password@db:5432/rewardio".to_string(),
            db_connect_max_retries: 1,
            db_connect_retry_delay_secs: 1,
            db_acquire_timeout_secs: 1,
        };

        let debug = format!("{config:?}");

        assert!(
            !debug.contains("jwt-signing-secret"),
            "secret leaked: {debug}"
        );
        assert!(!debug.contains("db-password"), "password leaked: {debug}");
        assert!(debug.contains("server_port: 3000"));
    }
}
