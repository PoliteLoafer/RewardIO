//! The domain of RewardIO: what the application knows and decides, without SQL, HTTP or a runtime.
//!
//! Each feature is a module with its own types, rules, errors, storage traits and service; what
//! several features share is at the root.

pub mod auth;
pub mod clock;
pub mod error;

pub use clock::{Clock, SystemClock};
pub use error::{InvalidInput, StoreError};
