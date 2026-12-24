use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("invalid tool arguments: {0}")]
    InvalidArguments(String),
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("approval required for {0}; explicit user permission is required")]
    ApprovalRequired(String),
    #[error("{0}")]
    Project(#[from] kiln_project::ProjectError),
    #[error("{0}")]
    Build(#[from] kiln_build::BuildError),
    #[error("{0}")]
    Serial(#[from] kiln_serial::SerialError),
    #[error("{0}")]
    Core(#[from] kiln_core::CoreError),
    #[error("{}", kiln_core::text::plain_io(.0))]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("internal tool error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, ToolError>;

#[derive(Debug, Error)]
pub enum McpServerError {
    #[error("MCP transport error: {0}")]
    Transport(String),
}
