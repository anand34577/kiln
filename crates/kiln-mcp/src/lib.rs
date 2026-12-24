//! MCP tools and the rmcp stdio transport.

pub mod error;
pub mod registry;
pub mod server;
pub mod types;

pub use error::{McpServerError, Result, ToolError};
pub use registry::{port_list, Change, Check, Health, ToolRegistry, Verdict};
pub use server::{serve_stdio, KilnMcpServer};
pub use types::{tool_definitions, ApprovalPolicy, ToolDefinition, ToolRisk};
