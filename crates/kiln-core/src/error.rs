use thiserror::Error;

/// Errors produced by core services.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("{}", crate::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("job not found: {0}")]
    JobNotFound(u64),
    #[error("operation cancelled")]
    Cancelled,
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;
