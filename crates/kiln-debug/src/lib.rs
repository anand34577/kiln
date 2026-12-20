//! Step-by-step debugging through GDB, whatever it is connected to: Kiln's
//! simulator, a debug probe's server, or another simulator.

pub mod mi;
mod session;

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use object::{Architecture, Object};

pub use session::Session;

#[derive(Debug, thiserror::Error)]
pub enum DebugError {
    #[error("{0} was not found. PlatformIO installs it with its toolchains. If you have it elsewhere, set its path in Preferences, under Tools.")]
    MissingGdb(&'static str),
    #[error("this program is for a processor Kiln has no debugger for")]
    UnknownProcessor,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, DebugError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Launch {
    pub gdb: PathBuf,
    /// The compiled program, with debug information.
    pub program: PathBuf,
    /// `host:port` of what runs it.
    pub address: String,
    /// Write the program to the target first.
    pub program_target: bool,
    pub breakpoints: BTreeSet<Breakpoint>,
}

/// A line to stop at, counted from 1.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Breakpoint {
    pub path: PathBuf,
    pub line: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Frame {
    pub level: usize,
    pub function: String,
    pub path: Option<PathBuf>,
    pub line: Option<usize>,
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub argument: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    Connected,
    Running,
    /// The program stopped, and why.
    Stopped(Reason),
    Stack(Vec<Frame>),
    Variables(Vec<Variable>),
    Registers(Vec<(String, String)>),
    /// An expression and its value, or why it has none.
    Evaluated(String, std::result::Result<String, String>),
    /// A breakpoint was placed, possibly on a later line that has code.
    Placed(Breakpoint, std::result::Result<usize, String>),
    Failed(String),
    Ended,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    Breakpoint,
    Step,
    Paused,
    /// The processor hit something it cannot run.
    Fault(String),
    Other(String),
}

/// The debugger for a compiled program, looked for next to the toolchains that
/// PlatformIO and the Arduino CLI install, then on the search path.
pub fn find_gdb(program: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(program)?;
    let file = object::File::parse(&*bytes).map_err(|e| DebugError::Failed(e.to_string()))?;
    let names = debugger_names(file.architecture())?;
    names
        .iter()
        .find_map(|name| kiln_core::tools::find(name))
        .ok_or(DebugError::MissingGdb(names[0]))
}

fn debugger_names(arch: Architecture) -> Result<&'static [&'static str]> {
    match arch {
        Architecture::Avr => Ok(&["avr-gdb"]),
        Architecture::Arm => Ok(&["arm-none-eabi-gdb"]),
        Architecture::Riscv32 => Ok(&["riscv32-esp-elf-gdb"]),
        Architecture::Xtensa => Ok(&["xtensa-esp-elf-gdb", "xtensa-esp32-elf-gdb"]),
        _ => Err(DebugError::UnknownProcessor),
    }
}

#[test]
fn esp_debuggers_follow_the_compiled_architecture() {
    assert_eq!(
        debugger_names(Architecture::Xtensa).unwrap()[0],
        "xtensa-esp-elf-gdb"
    );
    assert_eq!(
        debugger_names(Architecture::Riscv32).unwrap()[0],
        "riscv32-esp-elf-gdb"
    );
}
