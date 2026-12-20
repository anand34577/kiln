use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid project: {0}")]
    InvalidProject(String),
    #[error("path escapes the project workspace: {0}")]
    PathEscape(String),
    #[error("invalid edit: {0}")]
    InvalidEdit(String),
    #[error("document is not open: {0}")]
    DocumentNotOpen(String),
}

pub type Result<T> = std::result::Result<T, ProjectError>;
