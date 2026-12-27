//! Test support for the other crates, only ever a dev-dependency: in-memory adapters for the
//! traits of `rewardio-core`, and [`contract`] tests that every storage implementation passes, so
//! the in-memory one behaves like the real one.

mod adapters;
pub mod contract;
mod store;

pub use adapters::{FakeHasher, ManualClock, RecordingMailer, SentEmail};
pub use store::MemoryAuthStore;
