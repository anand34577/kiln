//! An interactive shell inside a pseudo terminal, rendered from a VT100 screen
//! model. The crate owns the process and the bytes; the UI only reads a screen
//! snapshot and writes keystrokes.

pub mod error;
pub mod keys;
pub mod palette;
pub mod query;
pub mod session;

pub use error::{Result, TerminalError};
pub use keys::{key_sequence, Key};
pub use palette::{indexed_rgb, resolve, Rgb};
pub use session::{shell_command, Terminal};
pub use vt100::{Color, Parser, Screen};
