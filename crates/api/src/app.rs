use crate::AppState;
use crate::auth;
use crate::config::Config;
use crate::hello;
use axum::{
    Router,
    routing::{get, post},
};
use tower_http::cors::CorsLayer;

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
        Router::new()
            .route("/api/hello", get(hello::handlers::hello))
            .route("/api/signup", post(auth::handlers::signup))
            .route("/api/signin", post(auth::handlers::signin))
            .route("/api/me", get(auth::handlers::me))
            .route("/api/logout", post(auth::handlers::logout))
            .layer(CorsLayer::permissive())
            .with_state(state)
    }

    /// Serves the API on `0.0.0.0:<server_port>` until the server stops.
    ///
    /// # Errors
    ///
    /// Returns an error if the port cannot be bound or the server fails.
    pub async fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        let addr = std::net::SocketAddr::from(([0, 0, 0, 0], self.config.server_port));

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
        axum::serve(listener, app).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tower::ServiceExt;

    #[derive(Debug)]
    struct TestMessageService;

    #[async_trait]
    impl rewardio_core::MessageService for TestMessageService {
        async fn get_hello_message(
            &self,
        ) -> Result<rewardio_core::Message, rewardio_core::RepositoryError> {
            Ok(rewardio_core::Message {
                message: "Hello from test".to_string(),
            })
        }
    }

    #[tokio::test]
    async fn test_app_new_and_router() {
        let config = Config {
            server_port: 3001,
            log_level: "info".to_string(),
            log_to_file: false,
            log_to_console: false,
            log_dir: "logs/back_logs".to_string(),
            database_path: "test_app_users.json".to_string(),
            auth_secret: "test-secret".to_string(),
            auth_cookie_secure: false,
            auth_session_ttl_secs: 3600,
            postgres_url: "postgres://rewardio:rewardio@localhost:5432/rewardio".to_string(),
            db_connect_max_retries: 1,
            db_connect_retry_delay_secs: 1,
            db_acquire_timeout_secs: 1,
        };

        let message_service =
            Arc::new(TestMessageService) as Arc<dyn rewardio_core::MessageService>;
        let user_repo = Arc::new(rewardio_infra::JsonUserRepository::new(
            config.database_path.clone().into(),
        ));
        let auth_service = Arc::new(rewardio_core::AuthServiceImpl {
            repository: user_repo,
        }) as Arc<dyn rewardio_core::AuthService>;

        let state = AppState {
            message_service,
            auth_service,
            session_manager: Arc::new(
                crate::auth::session::SessionManager::new(
                    &config.auth_secret,
                    config.auth_session_ttl_secs,
                    config.auth_cookie_secure,
                )
                .unwrap(),
            ),
        };

        let app_obj = App::new(config, state);
        assert_eq!(app_obj.config.server_port, 3001);

        let router = app_obj.router();

        let response = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/hello")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let _ = std::fs::remove_file("test_app_users.json");
        assert_eq!(response.status(), StatusCode::OK);
    }
}
