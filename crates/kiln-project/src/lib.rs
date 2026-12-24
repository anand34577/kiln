//! Sketch and PlatformIO project models plus the single-writer editor service.

pub mod diff;
pub mod document;
pub mod endings;
pub mod error;
pub mod project;

pub use document::{EditOrigin, EditorService, TextEdit};
pub use endings::Endings;
pub use error::{ProjectError, Result};
pub use project::{Guard, Project, ProjectKind};
