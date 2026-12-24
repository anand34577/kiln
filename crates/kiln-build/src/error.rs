use thiserror::Error;

#[derive(Debug, Error)]
pub enum BuildError {
    #[error("{}", kiln_core::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("could not run {program}: {message}")]
    Process { program: String, message: String },
    #[error("{0}")]
    InvalidRequest(String),
    #[error("backend does not support this operation: {0}")]
    Unsupported(String),
    #[error("{0}")]
    Backend(String),
    #[error("The task was stopped.")]
    Cancelled,
    #[error("The tool gave an answer Kiln could not read: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, BuildError>;
