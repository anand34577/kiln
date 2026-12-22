//! Answers about a sketch that need neither a language server nor a board:
//! where things are defined, which pins are in use, what fills the memory, what
//! a compiler error means and where a crash happened.
//!
//! Everything here is a pure function of text or a firmware file, so the
//! desktop app, the command line and AI agents all give the same answer.

pub mod crash;
pub mod disassembly;
pub mod explain;
pub mod memory;
pub mod pins;
pub mod source;

/// One source file as it is now, including unsaved edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SourceFile {
    /// Path inside the project, with forward slashes.
    pub path: String,
    pub text: String,
}

impl SourceFile {
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
        }
    }

    /// Whether the file holds C or C++ code.
    pub fn is_code(path: &str) -> bool {
        let extension = path.rsplit('.').next().unwrap_or_default();
        matches!(
            extension.to_ascii_lowercase().as_str(),
            "ino" | "pde" | "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp" | "hxx"
        )
    }
}

pub mod templates;
