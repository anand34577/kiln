//! A simulated Arduino board for running and debugging a sketch without
//! hardware. GDB connects to it as it would to a debug probe.

mod chip;
mod machine;
mod server;

use std::{
    net::TcpListener,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
};

pub use chip::{Chip, CHIPS};
pub use machine::{Fault, Machine};
use object::{Object, ObjectSection, ObjectSegment};

#[derive(Debug, thiserror::Error)]
pub enum SimulatorError {
    #[error("the simulator knows the ATmega328P (Uno, Nano) and the ATmega2560 (Mega), and this program is for another chip")]
    UnknownChip,
    #[error("the program could not be read: {0}")]
    Program(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, SimulatorError>;

/// How a pin is now.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Pin {
    pub output: bool,
    pub high: bool,
}

/// What can be seen and changed from outside while the program runs.
#[derive(Debug, Default)]
pub struct Board {
    pub pins: Vec<Pin>,
    /// Levels put on pins from outside. `None` leaves a pin unconnected.
    pub driven: Vec<Option<bool>>,
    /// Readings of the analog inputs, 0 to 1023.
    pub analog: [u16; 16],
    /// Bytes on their way to the sketch.
    pub input: Vec<u8>,
    pub fault: Option<String>,
    /// Simulated time.
    pub cycles: u64,
}

/// A running board. It stops when this is dropped.
pub struct Simulator {
    pub chip: &'static Chip,
    pub port: u16,
    pub board: Arc<Mutex<Board>>,
    /// What the sketch sends over its first serial port.
    pub output: mpsc::Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
}

impl Simulator {
    /// Load a compiled program and wait, halted, for a debugger on a local
    /// port.
    pub fn start(program: &Path) -> Result<Self> {
        let machine = load(&std::fs::read(program)?)?;
        let chip = machine.chip;
        // Only this computer can reach it, and only the first caller is heard.
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let board = Arc::new(Mutex::new(Board {
            pins: vec![Pin::default(); chip.pin_count()],
            driven: vec![None; chip.pin_count()],
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (sender, output) = mpsc::channel();
        let server = server::Server::new(machine, board.clone(), sender, stop.clone());
        std::thread::Builder::new()
            .name("simulator".into())
            .spawn(move || server.run(&listener))?;
        Ok(Self {
            chip,
            port,
            board,
            output,
            stop,
        })
    }
}

impl Drop for Simulator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The chip a program was compiled for, from the note avr-gcc leaves in it.
fn chip_of(file: &object::File) -> Option<&'static Chip> {
    let note = file.section_by_name(".note.gnu.avr.deviceinfo")?;
    let text = String::from_utf8_lossy(note.data().ok()?).to_lowercase();
    text.split('\0').find_map(Chip::named)
}

pub fn load(bytes: &[u8]) -> Result<Machine> {
    let wrong = |error: object::Error| SimulatorError::Program(error.to_string());
    let file = object::File::parse(bytes).map_err(wrong)?;
    if file.architecture() != object::Architecture::Avr {
        return Err(SimulatorError::UnknownChip);
    }
    let mut machine = Machine::new(chip_of(&file).ok_or(SimulatorError::UnknownChip)?);
    for (address, data) in loads(&file, bytes) {
        match address {
            0..0x80_0000 => machine.load(address as usize, data),
            0x81_0000..0x82_0000 => {
                let from = address as usize - 0x81_0000;
                for (cell, byte) in machine.eeprom.iter_mut().skip(from).zip(data) {
                    *cell = *byte;
                }
            }
            _ => {}
        }
    }
    Ok(machine)
}

/// What to put where. The load address matters, not the run address:
/// variables start out in flash.
fn loads<'a>(file: &object::File, bytes: &'a [u8]) -> Vec<(u64, &'a [u8])> {
    let object::File::Elf32(elf) = file else {
        return Vec::new();
    };
    elf.segments()
        .filter_map(|segment| {
            let (start, size) = segment.file_range();
            let data = bytes.get(start as usize..(start + size) as usize)?;
            let header = segment.elf_program_header();
            let address = header.p_paddr.get(elf.endian());
            (!data.is_empty()).then_some((u64::from(address), data))
        })
        .collect()
}
