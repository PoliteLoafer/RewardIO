//! The HTTP side of sign-up, sign-in, sessions, email verification and password reset.

pub mod cookie;
mod dto;
mod error;
mod extract;
mod handlers;
mod routes;

pub use extract::AuthUser;
pub use routes::router;
