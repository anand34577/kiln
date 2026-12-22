//! Build backend abstraction and real Arduino CLI / PlatformIO adapters.

pub mod arduino;
pub mod backend;
pub mod catalog;
pub mod database;
pub mod diagnostics;
pub mod error;
pub mod micropython;
pub mod packages;
pub mod platformio;
pub mod process;
pub mod types;

pub use arduino::{ArduinoBackend, Example};
pub use backend::{validate_build_dir, BackendRegistry, BuildBackend};
pub use database::CompileDatabase;
pub use diagnostics::{collect_artifacts, normalize_path, parse_diagnostics, parse_size_report};
pub use error::{BuildError, Result};
pub use platformio::{parse_environments, PlatformIoBackend};
pub use process::{run_capture, run_streaming, CommandSpec, ProcessResult};
pub use types::*;
