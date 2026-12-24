use thiserror::Error;

#[derive(Debug, Error)]
pub enum TerminalError {
    #[error("could not open a terminal: {0}")]
    Pty(String),
    #[error("{}", kiln_core::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("the terminal session has ended")]
    Ended,
}

pub type Result<T> = std::result::Result<T, TerminalError>;
