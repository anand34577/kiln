use thiserror::Error;

#[derive(Debug, Error)]
pub enum SerialError {
    #[error("{0}")]
    Serial(#[from] serialport::Error),
    #[error("{}", kiln_core::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("serial session is not open: {0}")]
    NotOpen(String),
    #[error("invalid serial request: {0}")]
    InvalidRequest(String),
    #[error("serial worker stopped: {0}")]
    WorkerStopped(String),
}

pub type Result<T> = std::result::Result<T, SerialError>;
