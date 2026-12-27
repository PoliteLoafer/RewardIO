//! The HTTP API: each feature brings its routes, and [`app::router`] puts them together.

pub mod app;
pub mod auth;
pub mod background;
pub mod config;
pub mod frontend;
pub mod http;
pub mod logger;
pub mod security;
pub mod server;
pub mod state;

pub use crate::config::Config;
pub use crate::state::AppState;
