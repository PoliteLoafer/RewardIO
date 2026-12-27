//! Runs the router: logging of requests, the listening socket and the shutdown signal.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, Response};
use std::net::SocketAddr;
use std::time::Duration;
use tower_http::trace::TraceLayer;
use tracing::Span;

/// Serves `router` on `0.0.0.0:<port>` until Ctrl+C or SIGTERM, then lets the requests in flight
/// finish.
///
/// # Errors
///
/// Returns an error if the port cannot be bound or the server fails.
pub async fn serve(router: Router, port: u16) -> std::io::Result<()> {
    let trace = TraceLayer::new_for_http()
        // The path only: a query may hold what does not belong in a log.
        .make_span_with(|request: &Request<Body>| {
            tracing::info_span!(
                "request",
                method = request.method().as_str(),
                uri = request.uri().path()
            )
        })
        .on_request(|_request: &Request<Body>, _span: &Span| {
            tracing::info!("started processing request");
        })
        .on_response(|response: &Response<_>, latency: Duration, _span: &Span| {
            tracing::info!(
                latency = ?latency,
                status = response.status().as_u16(),
                "finished processing request"
            );
        });

    let address = SocketAddr::from(([0, 0, 0, 0], port));
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(address = %address, "listening");

    // Connection info gives the rate limiter the client address.
    axum::serve(
        listener,
        router
            .layer(trace)
            .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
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
