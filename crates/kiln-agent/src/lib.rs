//! Built-in AI providers and bounded agent modes.

pub mod config;
pub mod error;
pub mod keychain;
pub mod provider;
pub mod service;
mod stream;

pub use config::{default_config_path, AgentConfig, ProviderConfig, ProviderKind};
pub use error::{AgentError, Result};
pub use provider::{
    AgentToolCall, ChatMessage, ChatProvider, ChatRequest, ChatResponse, OnText, ProviderClient,
};
pub use service::{AgentMode, AgentRun, AgentService, Exchange, Progress, ToolEvent};
