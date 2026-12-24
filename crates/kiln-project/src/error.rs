use thiserror::Error;

#[derive(Debug, Error)]
pub enum ProjectError {
    #[error("{}", kiln_core::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    InvalidProject(String),
    #[error("{0} is outside the project")]
    PathEscape(String),
    #[error("{0}")]
    InvalidEdit(String),
    /// A file operation failed; both parts are ready to show.
    #[error("Could not {action} {file}. {reason}")]
    File {
        action: &'static str,
        file: String,
        reason: String,
    },
    #[error("{0} was changed by another program while you were editing it.")]
    ChangedOnDisk(String),
    #[error("{0} is not a text file, so it cannot be edited here.")]
    NotText(String),
    /// Kiln's and Git's own folders are not for tools to change.
    #[error("{0} is in a protected folder. Tools may not change .git or .kiln.")]
    Protected(String),
    #[error("{0} is not open")]
    DocumentNotOpen(String),
}

pub type Result<T> = std::result::Result<T, ProjectError>;
