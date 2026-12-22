use rewardio_api::auth::cookie::SessionCookie;
use rewardio_api::logger;
use rewardio_api::security::client_ip::ClientIp;
use rewardio_api::security::rate_limit::{PASSWORD_REQUESTS_PER_MINUTE, RateLimiter};
use rewardio_api::{App, AppState, Config};
use rewardio_core::{
    AuthService, AuthServiceImpl, EmailLinkPolicy, EmailLinkRepository, LockoutPolicy,
    LoginAttemptRepository, Mailer, MessageService, PasswordHasher, SessionRepository, SystemClock,
    UserRepository,
};
use rewardio_infra::{
    Argon2Hasher, DbMessageService, HashCost, PostgresEmailLinkRepository, PostgresHelloRepository,
    PostgresLoginAttemptRepository, PostgresSessionRepository, PostgresUserRepository, SmtpMailer,
};
use sqlx::migrate::Migrator;
use sqlx::postgres::{PgPool, PgPoolOptions};
use std::num::NonZero;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Expired sessions, stale sign-in attempts and old email links are deleted this often.
const PURGE_INTERVAL: Duration = Duration::from_mins(10);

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

/// Deletes expired auth records until the process ends.
async fn purge_periodically(auth_service: Arc<dyn AuthService>) {
    let mut interval = tokio::time::interval(PURGE_INTERVAL);
    loop {
        interval.tick().await;
        if let Err(error) = auth_service.purge_expired().await {
            warn!(error = %error, "could not purge expired auth records");
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    let _guards = logger::init_logger(&config);

    // Settings are checked before anything starts: a missing pepper stops the server here.
    let (pepper, previous_pepper) = config.peppers()?;
    let session_policy = config.session_policy()?;
    let mailer = SmtpMailer::start(&config.mail_settings())?;

    let pool = Arc::new(init_db(&config).await?);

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

    let hello_repository = Arc::new(PostgresHelloRepository::new(Arc::clone(&pool)));
    let message_service =
        Arc::new(DbMessageService::new(hello_repository)) as Arc<dyn MessageService>;
    let auth_service = Arc::new(AuthServiceImpl {
        users: Arc::new(PostgresUserRepository::new(Arc::clone(&pool))) as Arc<dyn UserRepository>,
        sessions: Arc::new(PostgresSessionRepository::new(Arc::clone(&pool)))
            as Arc<dyn SessionRepository>,
        login_attempts: Arc::new(PostgresLoginAttemptRepository::new(Arc::clone(&pool)))
            as Arc<dyn LoginAttemptRepository>,
        email_links: Arc::new(PostgresEmailLinkRepository::new(Arc::clone(&pool)))
            as Arc<dyn EmailLinkRepository>,
        hasher: Arc::new(hasher) as Arc<dyn PasswordHasher>,
        mailer: Arc::new(mailer) as Arc<dyn Mailer>,
        clock: Arc::new(SystemClock),
        session_policy,
        lockout_policy: LockoutPolicy::DEFAULT,
        email_link_policy: EmailLinkPolicy::DEFAULT,
    }) as Arc<dyn AuthService>;

    tokio::spawn(purge_periodically(Arc::clone(&auth_service)));

    let state = AppState {
        message_service,
        auth_service,
        session_cookie: SessionCookie::new(
            config.auth_cookie_secure,
            session_policy.absolute_timeout().whole_seconds(),
        ),
        password_rate_limit: Arc::new(RateLimiter::new(
            PASSWORD_REQUESTS_PER_MINUTE,
            Duration::from_mins(1),
        )),
        client_ip: ClientIp::new(config.trusted_proxy_hops),
    };

    let app = App::new(config, state);
    if let Err(e) = app.run().await {
        error!("Application error: {:?}", e);
        return Err(e);
    }

    Ok(())
}
