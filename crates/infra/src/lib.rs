//! The adapters between the domain and the outside world: PostgreSQL, Argon2id and SMTP. They
//! implement the traits of `rewardio-core` and hold no business rules.

pub mod auth;
mod error;
