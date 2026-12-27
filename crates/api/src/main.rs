//! Reads the settings, connects the adapters to the domain and serves the API.

use rewardio_api::auth::cookie::SessionCookie;
use rewardio_api::background::Background;
use rewardio_api::security::client_ip::ClientIp;
use rewardio_api::security::rate_limit::{AUTH_REQUESTS_PER_MINUTE, RateLimit};
use rewardio_api::{AppState, Config, app, logger, server};
use rewardio_core::SystemClock;
use rewardio_core::auth::{AuthAdapters, AuthPolicies, AuthService};
use rewardio_infra::auth::{Argon2Hasher, HashCost, PostgresAuthStore, SmtpMailer};
use sqlx::migrate::Migrator;
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::num::NonZero;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn connect_postgres_with_retry(config: &Config) -> Result<PgPool, sqlx::Error> {
    let mut last_error: Option<sqlx::Error> = None;

    for attempt in 1..=config.db_connect_max_retries {
        match PgPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(Duration::from_secs(config.db_acquire_timeout_secs))
            .connect(config.postgres_url.as_str())
            .await
        {
            Ok(pool) => return Ok(pool),
            Err(error) => {
                warn!(
                    attempt,
                    max_retries = config.db_connect_max_retries,
                    "failed to connect to postgres: {error}"
                );
                last_error = Some(error);

                if attempt < config.db_connect_max_retries {
                    tokio::time::sleep(Duration::from_secs(config.db_connect_retry_delay_secs))
                        .await;
                }
            }
        }
    }

    Err(last_error.expect("last_error should be set when retries are exhausted"))
}

async fn init_db(config: &Config) -> Result<PgPool, Box<dyn std::error::Error>> {
    let pool = connect_postgres_with_retry(config).await?;

    info!("running database migrations");
    if let Err(error) = MIGRATOR.run(&pool).await {
        error!("database migrations failed: {error}");
        return Err(error.into());
    }
    info!("database migrations completed successfully");

    Ok(pool)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    let _guards = logger::init_logger(&config);

    // Settings are checked before anything starts: a missing pepper stops the server here.
    let (pepper, previous_pepper) = config.peppers()?;
    let session_policy = config.session_policy()?;
    let mailer = SmtpMailer::new(&config.mail_settings())?;
    let frontend = config.frontend()?;

    let pool = init_db(&config).await?;

    // One hashing slot per CPU: more would only queue on the cores and multiply memory use.
    let hashing_slots = std::thread::available_parallelism().map_or(1, NonZero::get);
    // Building the hasher computes one hash; it runs off the async runtime like all hashing.
    let hasher = tokio::task::spawn_blocking(move || {
        Argon2Hasher::new(
            pepper,
            previous_pepper,
            HashCost::RECOMMENDED,
            hashing_slots,
        )
    })
    .await??;
    info!(hashing_slots, "password hasher ready");

    let auth = Arc::new(AuthService::new(
        AuthAdapters {
            store: Arc::new(PostgresAuthStore::new(pool)),
            hasher: Arc::new(hasher),
            mailer: Arc::new(mailer),
            clock: Arc::new(SystemClock),
        },
        AuthPolicies::new(session_policy),
    ));
    let background = Background::default();
    background.start(&auth);

    let state = AppState {
        auth,
        session_cookie: SessionCookie::new(
            config.auth_cookie_secure,
            session_policy.absolute_timeout().whole_seconds(),
        ),
        auth_rate_limit: RateLimit::per_minute(
            AUTH_REQUESTS_PER_MINUTE,
            ClientIp::new(config.trusted_proxy_hops),
        ),
        background: background.tasks(),
    };

    let served = server::serve(app::router(state, frontend.as_deref()), config.server_port).await;
    background.shut_down().await;
    if let Err(error) = &served {
        error!(error = %error, "server failed");
    }
    Ok(served?)
}
