//! Runs the machine and answers GDB's remote protocol.

use std::{
    collections::HashSet,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, TryRecvError},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use crate::{Board, Machine, Pin};

/// Instructions between looks at the debugger, the pins and the clock.
const SLICE: usize = 2_000;
const CLOCK: u64 = 16_000_000;

/// Where GDB sees data memory and EEPROM. Flash starts at zero.
const DATA: u32 = 0x80_0000;
const EEPROM: u32 = 0x81_0000;

pub(crate) struct Server {
    machine: Machine,
    board: Arc<Mutex<Board>>,
    output: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    breakpoints: HashSet<u32>,
    running: bool,
    /// Real and simulated time when the program last started moving.
    pace: (Instant, u64),
}

impl Server {
    pub fn new(
        machine: Machine,
        board: Arc<Mutex<Board>>,
        output: Sender<Vec<u8>>,
        stop: Arc<AtomicBool>,
    ) -> Self {
        Self {
            machine,
            board,
            output,
            stop,
            breakpoints: HashSet::new(),
            running: false,
            pace: (Instant::now(), 0),
        }
    }

    pub fn run(mut self, listener: &TcpListener) {
        let Some(stream) = self.wait_for_debugger(listener) else {
            return;
        };
        if let Err(error) = self.serve(stream) {
            tracing::debug!(%error, "the simulator's debugger went away");
        }
    }

    fn wait_for_debugger(&self, listener: &TcpListener) -> Option<TcpStream> {
        listener.set_nonblocking(true).ok()?;
        while !self.stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).ok()?;
                    return Some(stream);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        None
    }

    fn serve(&mut self, mut stream: TcpStream) -> std::io::Result<()> {
        stream.set_nodelay(true)?;
        let (sender, incoming) = mpsc::channel();
        let mut reader = stream.try_clone()?;
        // Ends when the connection does.
        std::thread::spawn(move || {
            let mut bytes = [0; 4096];
            while let Ok(count @ 1..) = reader.read(&mut bytes) {
                if sender.send(bytes[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        let result = self.answer(&mut stream, &incoming);
        let _ = stream.shutdown(std::net::Shutdown::Both);
        result
    }

    fn answer(
        &mut self,
        stream: &mut TcpStream,
        incoming: &Receiver<Vec<u8>>,
    ) -> std::io::Result<()> {
        let mut buffer = Vec::new();
        while !self.stop.load(Ordering::Relaxed) {
            if self.running {
                match incoming.try_recv() {
                    Ok(bytes) => buffer.extend(bytes),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => return Ok(()),
                }
                if let Some(at) = buffer.iter().position(|byte| *byte == 3) {
                    buffer.drain(..=at);
                    self.halt(stream, "S02")?;
                } else if let Some(reply) = self.run_slice() {
                    self.halt(stream, &reply)?;
                }
                continue;
            }
            match incoming.recv_timeout(Duration::from_millis(50)) {
                Ok(bytes) => buffer.extend(bytes),
                Err(mpsc::RecvTimeoutError::Timeout) => self.share(),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
            while let Some(packet) = take_packet(&mut buffer) {
                let Some(packet) = packet else {
                    stream.write_all(b"-")?;
                    continue;
                };
                stream.write_all(b"+")?;
                if packet == "k" {
                    return Ok(());
                }
                if let Some(reply) = self.handle(&packet) {
                    send(stream, &reply)?;
                }
                if packet.starts_with('D') {
                    return Ok(());
                }
                if self.running {
                    break;
                }
            }
        }
        Ok(())
    }

    fn halt(&mut self, stream: &mut TcpStream, reply: &str) -> std::io::Result<()> {
        self.running = false;
        self.share();
        send(stream, reply)
    }

    /// Run for a moment. Returns the reason when the program stopped.
    fn run_slice(&mut self) -> Option<String> {
        for _ in 0..SLICE {
            if let Err(fault) = self.machine.step() {
                if let Ok(mut board) = self.board.lock() {
                    board.fault = Some(fault.to_string());
                }
                return Some("S04".into());
            }
            if let Some(address) = self.machine.touched.take() {
                return Some(format!("T05watch:{:x};", DATA + u32::from(address)));
            }
            if self.breakpoints.contains(&self.machine.program_counter()) {
                return Some("S05".into());
            }
        }
        self.share();
        // Keep to the speed of a real board.
        let simulated = self.machine.cycles.saturating_sub(self.pace.1);
        let due = Duration::from_micros(simulated * 1_000_000 / CLOCK);
        let spent = self.pace.0.elapsed();
        if let Some(early) = due.checked_sub(spent) {
            if early > Duration::from_millis(2) {
                std::thread::sleep(early);
            }
        } else if spent > due + Duration::from_millis(250) {
            // This computer is too slow to keep up; do not race to catch up.
            self.pace = (Instant::now(), self.machine.cycles);
        }
        None
    }

    /// Show the board's state outside and take over what was changed there.
    fn share(&mut self) {
        if !self.machine.sent.is_empty() {
            let _ = self.output.send(std::mem::take(&mut self.machine.sent));
        }
        let Ok(mut board) = self.board.lock() else {
            return;
        };
        for index in 0..board.pins.len() {
            let level = board.driven[index];
            self.machine.drive(index, level);
            let (output, high) = self.machine.pin(index);
            board.pins[index] = Pin { output, high };
        }
        self.machine.analog = board.analog;
        board.cycles = self.machine.cycles;
        let input = std::mem::take(&mut board.input);
        drop(board);
        self.machine.receive(&input);
    }

    /// Answer one request. `None` means the answer comes when the program
    /// stops.
    fn handle(&mut self, packet: &str) -> Option<String> {
        let rest = packet.get(1..).unwrap_or_default();
        let reply = match packet.as_bytes().first()? {
            b'?' => "S05".into(),
            b'g' => (0..35).map(|number| self.register(number)).collect(),
            b'G' => {
                let mut left = rest;
                for number in 0..35 {
                    let size = register_size(number) * 2;
                    let Some(value) = left.get(..size) else { break };
                    self.set_register(number, value);
                    left = &left[size..];
                }
                "OK".into()
            }
            b'p' => match usize::from_str_radix(rest, 16) {
                Ok(number) if number < 35 => self.register(number),
                _ => "E01".into(),
            },
            b'P' => match rest.split_once('=') {
                Some((number, value)) => {
                    let number = usize::from_str_radix(number, 16).unwrap_or(usize::MAX);
                    self.set_register(number, value);
                    "OK".into()
                }
                None => "E01".into(),
            },
            b'm' => match span(rest) {
                Some((address, length)) => (0..length.min(2048))
                    .map(|offset| format!("{:02x}", self.byte(address.wrapping_add(offset))))
                    .collect(),
                None => "E01".into(),
            },
            b'M' => {
                let (place, bytes) = rest.split_once(':').unwrap_or_default();
                match (span(place), unhex(bytes)) {
                    (Some((address, _)), Some(bytes)) => {
                        for (offset, byte) in bytes.iter().enumerate() {
                            self.set_byte(address.wrapping_add(offset as u32), *byte);
                        }
                        "OK".into()
                    }
                    _ => "E01".into(),
                }
            }
            b's' => {
                self.resume_at(rest);
                return Some(match self.machine.step() {
                    Ok(()) => {
                        self.share();
                        "S05".into()
                    }
                    Err(fault) => {
                        if let Ok(mut board) = self.board.lock() {
                            board.fault = Some(fault.to_string());
                        }
                        "S04".into()
                    }
                });
            }
            b'c' => {
                self.resume_at(rest);
                self.pace = (Instant::now(), self.machine.cycles);
                self.machine.touched = None;
                self.running = true;
                return None;
            }
            b'Z' | b'z' => self.set_stop(packet),
            b'H' | b'T' | b'D' => "OK".into(),
            b'q' if packet.starts_with("qSupported") => "PacketSize=1000".into(),
            b'q' if packet.starts_with("qAttached") => "1".into(),
            // `monitor reset`
            b'q' if packet == "qRcmd,7265736574" => {
                self.machine.reset();
                if let Ok(mut board) = self.board.lock() {
                    board.fault = None;
                }
                "OK".into()
            }
            _ => String::new(),
        };
        Some(reply)
    }

    fn resume_at(&mut self, address: &str) {
        if let Ok(address) = u32::from_str_radix(address, 16) {
            self.machine.set_program_counter(address);
        }
    }

    /// Breakpoints and, for writes to data, watchpoints.
    fn set_stop(&mut self, packet: &str) -> String {
        let insert = packet.starts_with('Z');
        let mut parts = packet[1..].split(',');
        let kind = parts.next().unwrap_or_default();
        let number = |part: Option<&str>| u32::from_str_radix(part?, 16).ok();
        let (Some(address), Some(size)) = (number(parts.next()), number(parts.next())) else {
            return "E01".into();
        };
        match kind {
            "0" | "1" => {
                if insert {
                    self.breakpoints.insert(address);
                } else {
                    self.breakpoints.remove(&address);
                }
            }
            "2" if (DATA..EEPROM).contains(&address) => {
                let place = ((address - DATA) as u16, size as u16);
                self.machine.watched.retain(|watched| *watched != place);
                if insert {
                    self.machine.watched.push(place);
                }
            }
            _ => return String::new(),
        }
        "OK".into()
    }

    /// A register as GDB wants it: 32 general ones, status, stack, program.
    fn register(&self, number: usize) -> String {
        match number {
            0..=31 => format!("{:02x}", self.machine.peek(number as u16)),
            32 => format!("{:02x}", self.machine.peek(0x5f)),
            33 => hex(&self.machine.stack().to_le_bytes()),
            _ => hex(&self.machine.program_counter().to_le_bytes()),
        }
    }

    fn set_register(&mut self, number: usize, value: &str) {
        let Some(bytes) = unhex(value).filter(|bytes| bytes.len() >= register_size(number)) else {
            return;
        };
        match number {
            0..=31 => self.machine.poke(number as u16, bytes[0]),
            32 => self.machine.poke(0x5f, bytes[0]),
            33 => self
                .machine
                .set_stack(u16::from_le_bytes([bytes[0], bytes[1]])),
            34 => self
                .machine
                .set_program_counter(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])),
            _ => {}
        }
    }

    fn byte(&self, address: u32) -> u8 {
        match address {
            0..DATA => self.machine.flash_byte(address as usize),
            DATA..EEPROM => self.machine.peek((address - DATA) as u16),
            _ => self
                .machine
                .eeprom
                .get((address - EEPROM) as usize)
                .copied()
                .unwrap_or(0),
        }
    }

    fn set_byte(&mut self, address: u32, value: u8) {
        match address {
            0..DATA => self.machine.load(address as usize, &[value]),
            DATA..EEPROM => self.machine.poke((address - DATA) as u16, value),
            _ => {
                if let Some(cell) = self.machine.eeprom.get_mut((address - EEPROM) as usize) {
                    *cell = value;
                }
            }
        }
    }
}

fn register_size(number: usize) -> usize {
    match number {
        33 => 2,
        34 => 4,
        _ => 1,
    }
}

fn span(text: &str) -> Option<(u32, u32)> {
    let (address, length) = text.split_once(',')?;
    Some((
        u32::from_str_radix(address, 16).ok()?,
        u32::from_str_radix(length, 16).ok()?,
    ))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() {
        return None;
    }
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok())
        .collect()
}

fn checksum(text: &[u8]) -> u8 {
    text.iter().fold(0, |sum, byte| sum.wrapping_add(*byte))
}

fn send(stream: &mut TcpStream, reply: &str) -> std::io::Result<()> {
    let sum = checksum(reply.as_bytes());
    stream.write_all(format!("${reply}#{sum:02x}").as_bytes())
}

/// Cut the next `$packet#checksum` off the front. `Some(None)` is one that
/// arrived damaged.
fn take_packet(buffer: &mut Vec<u8>) -> Option<Option<String>> {
    let start = buffer.iter().position(|byte| *byte == b'$')?;
    let end = start + buffer[start..].iter().position(|byte| *byte == b'#')?;
    if buffer.len() < end + 3 {
        return None;
    }
    let text = buffer[start + 1..end].to_vec();
    let sum = std::str::from_utf8(&buffer[end + 1..end + 3])
        .ok()
        .and_then(|sum| u8::from_str_radix(sum, 16).ok());
    buffer.drain(..end + 3);
    Some(if sum == Some(checksum(&text)) {
        String::from_utf8(text).ok()
    } else {
        None
    })
}
