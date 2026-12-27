//! The in-memory store keeps the contract of the storage traits.

use rewardio_testing::{MemoryAuthStore, contract};

macro_rules! memory_test {
    ($name:ident) => {
        #[tokio::test]
        async fn $name() {
            contract::$name(&MemoryAuthStore::default()).await;
        }
    };
}

rewardio_testing::store_contract!(memory_test);
