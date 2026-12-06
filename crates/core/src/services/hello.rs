use crate::{Message, RepositoryError};
use async_trait::async_trait;
use std::fmt;

#[async_trait]
pub trait MessageService: Send + Sync + fmt::Debug {
    async fn get_hello_message(&self) -> Result<Message, RepositoryError>;
}
