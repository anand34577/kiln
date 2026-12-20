//! An AVR processor with the parts of the chip that sketches lean on: timers,
//! the first serial port, pins, analog inputs, EEPROM, and an empty I2C and SPI
//! bus. Enough for `delay`, `millis`, `Serial`, `digitalWrite`, `analogRead`,
//! `tone` and interrupts to behave.

use std::collections::VecDeque;

use crate::chip::Chip;

// Data addresses shared by every supported chip.
const PCIFR: u16 = 0x3b;
const EIFR: u16 = 0x3c;
const EIMSK: u16 = 0x3d;
const EECR: u16 = 0x3f;
const EEDR: u16 = 0x40;
const EEARL: u16 = 0x41;
const SPCR: u16 = 0x4c;
const SPSR: u16 = 0x4d;
const SPDR: u16 = 0x4e;
const RAMPZ: u16 = 0x5b;
const EIND: u16 = 0x5c;
const SPL: u16 = 0x5d;
const SREG: u16 = 0x5f;
const PCICR: u16 = 0x68;
const EICRA: u16 = 0x69;
const PCMSK0: u16 = 0x6b;
const ADCL: u16 = 0x78;
const ADCSRA: u16 = 0x7a;
const ADCSRB: u16 = 0x7b;
const ADMUX: u16 = 0x7c;
const TWSR: u16 = 0xb9;
const TWDR: u16 = 0xbb;
const TWCR: u16 = 0xbc;
const UCSR0A: u16 = 0xc0;
const UCSR0B: u16 = 0xc1;
const UBRR0L: u16 = 0xc4;
const UDR0: u16 = 0xc6;

const C: u8 = 1;
const Z: u8 = 2;
const N: u8 = 4;
const V: u8 = 8;
const S: u8 = 16;
const H: u8 = 32;
const T: u8 = 64;
const I: u8 = 128;

/// Why the program cannot go on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    /// Nothing was programmed at this byte address.
    EmptyFlash(u32),
    UnknownInstruction(u32),
    /// The stack grew into the registers.
    StackOverflow,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyFlash(at) => {
                write!(formatter, "The program jumped to empty flash at {at:#x}")
            }
            Self::UnknownInstruction(at) => {
                write!(formatter, "There is no instruction like the one at {at:#x}")
            }
            Self::StackOverflow => write!(formatter, "The stack used up all memory"),
        }
    }
}

struct Timer {
    control_a: u16,
    count: u16,
    compare_a: u16,
    compare_b: u16,
    flags: u16,
    mask: u16,
    wide: bool,
    dividers: [u16; 8],
}

const TIMERS: [Timer; 3] = [
    Timer {
        control_a: 0x44,
        count: 0x46,
        compare_a: 0x47,
        compare_b: 0x48,
        flags: 0x35,
        mask: 0x6e,
        wide: false,
        dividers: [0, 1, 8, 64, 256, 1024, 0, 0],
    },
    Timer {
        control_a: 0x80,
        count: 0x84,
        compare_a: 0x88,
        compare_b: 0x8a,
        flags: 0x36,
        mask: 0x6f,
        wide: true,
        dividers: [0, 1, 8, 64, 256, 1024, 0, 0],
    },
    Timer {
        control_a: 0xb0,
        count: 0xb2,
        compare_a: 0xb3,
        compare_b: 0xb4,
        flags: 0x37,
        mask: 0x70,
        wide: false,
        dividers: [0, 1, 8, 32, 64, 128, 256, 1024],
    },
];

pub struct Machine {
    pub chip: &'static Chip,
    /// Program memory as words.
    flash: Vec<u16>,
    data: Vec<u8>,
    pub eeprom: Vec<u8>,
    /// In words.
    pc: u32,
    pub cycles: u64,
    prescale: [u32; 3],
    /// The high byte of a 16-bit timer register, held between two accesses.
    held: u8,
    /// Cycles until the byte being sent has left, and whether one waits.
    sending: u32,
    waiting: bool,
    receive_in: u32,
    incoming: VecDeque<u8>,
    pub sent: Vec<u8>,
    converting: u32,
    /// What each analog channel reads, 0 to 1023.
    pub analog: [u16; 16],
    /// What drives each port from outside: which pins, and to what level.
    driven: Vec<(u8, u8)>,
    levels: Vec<u8>,
    /// An interrupt waits for one instruction after `sei` and `reti`.
    settle: bool,
    pub watched: Vec<(u16, u16)>,
    /// A watched address that was just written.
    pub touched: Option<u16>,
}

impl Machine {
    pub fn new(chip: &'static Chip) -> Self {
        let mut machine = Self {
            chip,
            flash: vec![0xffff; chip.flash / 2],
            data: vec![0; chip.ram_end as usize + 1],
            eeprom: vec![0xff; chip.eeprom],
            pc: 0,
            cycles: 0,
            prescale: [0; 3],
            held: 0,
            sending: 0,
            waiting: false,
            receive_in: 0,
            incoming: VecDeque::new(),
            sent: Vec::new(),
            converting: 0,
            analog: [0; 16],
            driven: vec![(0, 0); chip.ports.len()],
            levels: vec![0; chip.ports.len()],
            settle: false,
            watched: Vec::new(),
            touched: None,
        };
        machine.reset();
        machine
    }

    /// Start again. Flash, EEPROM and what is wired to the pins stay.
    pub fn reset(&mut self) {
        self.data.fill(0);
        self.pc = 0;
        self.prescale = [0; 3];
        (self.sending, self.waiting) = (0, false);
        (self.receive_in, self.converting) = (0, 0);
        self.incoming.clear();
        self.data[UCSR0A as usize] = 0x20;
        self.set_stack(self.chip.ram_end);
    }

    pub fn load(&mut self, address: usize, bytes: &[u8]) {
        for (offset, byte) in bytes.iter().enumerate() {
            let at = address + offset;
            if let Some(word) = self.flash.get_mut(at / 2) {
                let mut pair = word.to_le_bytes();
                pair[at % 2] = *byte;
                *word = u16::from_le_bytes(pair);
            }
        }
    }

    pub fn flash_byte(&self, address: usize) -> u8 {
        self.flash
            .get(address / 2)
            .map_or(0xff, |word| word.to_le_bytes()[address % 2])
    }

    /// The program counter as a byte address.
    pub fn program_counter(&self) -> u32 {
        self.pc * 2
    }

    pub fn set_program_counter(&mut self, address: u32) {
        self.pc = address / 2;
    }

    pub fn stack(&self) -> u16 {
        u16::from_le_bytes([self.data[SPL as usize], self.data[SPL as usize + 1]])
    }

    pub fn set_stack(&mut self, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.data[SPL as usize] = low;
        self.data[SPL as usize + 1] = high;
    }

    /// Look at data memory without disturbing it.
    pub fn peek(&self, address: u16) -> u8 {
        if let Some(value) = self.pin_register(address) {
            return value;
        }
        self.data.get(address as usize).copied().unwrap_or(0)
    }

    /// Change data memory from the debugger.
    pub fn poke(&mut self, address: u16, value: u8) {
        if let Some(byte) = self.data.get_mut(address as usize) {
            *byte = value;
        }
    }

    pub fn receive(&mut self, bytes: &[u8]) {
        self.incoming.extend(bytes);
    }

    /// Drive a pin from outside, or let go of it with `None`.
    pub fn drive(&mut self, pin: usize, level: Option<bool>) {
        let Some((address, bit)) = self.chip.pin(pin) else {
            return;
        };
        let Some(index) = self.chip.ports.iter().position(|port| port.1 == address) else {
            return;
        };
        let (mask, value) = &mut self.driven[index];
        *mask &= !(1 << bit);
        *value &= !(1 << bit);
        if let Some(level) = level {
            *mask |= 1 << bit;
            *value |= u8::from(level) << bit;
        }
        self.watch_pins();
    }

    /// Whether a pin is an output, and its level.
    pub fn pin(&self, pin: usize) -> (bool, bool) {
        let Some((address, bit)) = self.chip.pin(pin) else {
            return (false, false);
        };
        let output = self.data[address as usize + 1] >> bit & 1 == 1;
        (output, self.peek(address) >> bit & 1 == 1)
    }

    fn pin_register(&self, address: u16) -> Option<u8> {
        if !(0x20..0x35).contains(&address) && !(0x100..0x10c).contains(&address) {
            return None;
        }
        let index = self.chip.ports.iter().position(|port| port.1 == address)?;
        let at = address as usize;
        let (direction, port) = (self.data[at + 1], self.data[at + 2]);
        let (mask, value) = self.driven[index];
        // An input nobody drives reads high through its pull-up, else low.
        let input = (value & mask) | (port & !mask);
        Some((port & direction) | (input & !direction))
    }

    /// Raise pin interrupts for levels that changed.
    fn watch_pins(&mut self) {
        for index in 0..self.chip.ports.len() {
            let (letter, address) = self.chip.ports[index];
            let now = self.pin_register(address).unwrap_or(0);
            let before = std::mem::replace(&mut self.levels[index], now);
            let changed = now ^ before;
            if changed == 0 {
                continue;
            }
            for (number, (port, bit)) in self.chip.external_pins.iter().enumerate() {
                if *port != letter || changed >> bit & 1 == 0 {
                    continue;
                }
                let control = self.data[EICRA as usize + number / 4] >> (number % 4 * 2) & 3;
                let rising = now >> bit & 1 == 1;
                if control == 1 || (control == 2 && !rising) || (control == 3 && rising) {
                    self.data[EIFR as usize] |= 1 << number;
                }
            }
            for (number, port) in self.chip.change_ports.iter().enumerate() {
                if *port == Some(letter) && self.data[PCMSK0 as usize + number] & changed != 0 {
                    self.data[PCIFR as usize] |= 1 << number;
                }
            }
        }
    }

    fn read(&mut self, address: u16) -> u8 {
        if !(0x20..0x200).contains(&address) {
            return self.data.get(address as usize).copied().unwrap_or(0);
        }
        match address {
            UDR0 => {
                self.data[UCSR0A as usize] &= !0x80;
                self.data[UDR0 as usize]
            }
            // The low byte of a 16-bit timer register brings the high one along.
            0x84 | 0x88 | 0x8a | 0x86 => {
                self.held = self.data[address as usize + 1];
                self.data[address as usize]
            }
            0x85 => self.held,
            _ => self.peek(address),
        }
    }

    fn write(&mut self, address: u16, value: u8) {
        for (start, length) in &self.watched {
            if address >= *start && address - *start < *length {
                self.touched = Some(address);
            }
        }
        let at = address as usize;
        if at >= self.data.len() {
            return;
        }
        if !(0x20..0x200).contains(&address) || (address >= 0x100 && !self.chip.wide) {
            self.data[at] = value;
            return;
        }
        if let Some(index) = self
            .chip
            .ports
            .iter()
            .position(|port| (port.1..port.1 + 3).contains(&address))
        {
            let base = self.chip.ports[index].1;
            if address == base {
                // Writing ones to PIN flips the outputs.
                self.data[at + 2] ^= value;
            } else {
                self.data[at] = value;
            }
            self.watch_pins();
            return;
        }
        match address {
            // Flags are cleared by writing a one.
            PCIFR | EIFR | 0x35 | 0x36 | 0x37 => self.data[at] &= !value,
            0x85 | 0x87 | 0x89 | 0x8b => self.held = value,
            0x84 | 0x86 | 0x88 | 0x8a => {
                self.data[at] = value;
                self.data[at + 1] = self.held;
            }
            UCSR0A => {
                let flags = self.data[at];
                let kept = flags & 0xbc & if value & 0x40 != 0 { 0xbf } else { 0xff };
                self.data[at] = kept | (value & 0x43 & !0x40) | (flags & 0x40 & !value);
            }
            UDR0 => {
                if self.data[UCSR0B as usize] & 0x08 != 0 {
                    self.sent.push(value);
                    self.data[UCSR0A as usize] &= !0x40;
                    if self.sending == 0 {
                        self.sending = self.byte_time();
                    } else {
                        self.waiting = true;
                        self.data[UCSR0A as usize] &= !0x20;
                    }
                }
            }
            ADCSRA => {
                let mut value = value;
                if value & 0x10 != 0 {
                    value &= !0x10;
                } else {
                    value |= self.data[at] & 0x10;
                }
                if value & 0xc0 == 0xc0 && self.converting == 0 {
                    self.converting = 13 << (value & 7).max(1);
                }
                self.data[at] = value;
            }
            EECR => self.eeprom_access(value),
            SPDR => {
                // Nothing is connected, so the bus reads back as ones.
                self.data[at] = 0xff;
                if self.data[SPCR as usize] & 0x40 != 0 {
                    self.data[SPSR as usize] |= 0x80;
                }
            }
            TWCR => self.bus(value),
            SREG => {
                if value & I != 0 && self.data[at] & I == 0 {
                    self.settle = true;
                }
                self.data[at] = value;
            }
            _ => self.data[at] = value,
        }
    }

    fn eeprom_access(&mut self, value: u8) {
        let low = self.data[EEARL as usize];
        let high = self.data[EEARL as usize + 1];
        let at = usize::from(u16::from_le_bytes([low, high])) % self.eeprom.len();
        if value & 1 != 0 {
            self.data[EEDR as usize] = self.eeprom[at];
        }
        if value & 2 != 0 && self.data[EECR as usize] & 4 != 0 {
            self.eeprom[at] = self.data[EEDR as usize];
            self.data[EECR as usize] = value & 0x38;
            return;
        }
        self.data[EECR as usize] = value & 0x3c;
    }

    /// An I2C bus with nothing on it: every address goes unanswered, which is
    /// what a sketch sees when a sensor is missing.
    fn bus(&mut self, value: u8) {
        let mut control = value & 0x7f;
        if value & 0x80 != 0 && value & 0x04 != 0 {
            let status = if value & 0x20 != 0 {
                0x08
            } else if value & 0x10 != 0 {
                control &= !0x10;
                self.data[TWCR as usize] = control;
                self.data[TWSR as usize] = 0xf8;
                return;
            } else if self.data[TWSR as usize] & 0xf8 == 0x08 {
                if self.data[TWDR as usize] & 1 == 0 {
                    0x20
                } else {
                    0x48
                }
            } else {
                0x30
            };
            self.data[TWSR as usize] = status | (self.data[TWSR as usize] & 3);
            control |= 0x80;
        }
        self.data[TWCR as usize] = control;
    }

    fn byte_time(&self) -> u32 {
        let low = self.data[UBRR0L as usize];
        let high = self.data[UBRR0L as usize + 1] & 0x0f;
        let divider = u32::from(u16::from_le_bytes([low, high])) + 1;
        let fast = self.data[UCSR0A as usize] & 2 != 0;
        divider * if fast { 80 } else { 160 }
    }

    /// Let time pass for everything around the processor.
    fn run_parts(&mut self, cycles: u32) {
        for index in 0..TIMERS.len() {
            self.run_timer(index, cycles);
        }
        if self.sending > 0 {
            self.sending = self.sending.saturating_sub(cycles);
            if self.sending == 0 {
                if std::mem::take(&mut self.waiting) {
                    self.sending = self.byte_time();
                    self.data[UCSR0A as usize] |= 0x20;
                } else {
                    self.data[UCSR0A as usize] |= 0x40;
                }
            }
        }
        self.receive_in = self.receive_in.saturating_sub(cycles);
        if self.receive_in == 0
            && !self.incoming.is_empty()
            && self.data[UCSR0B as usize] & 0x10 != 0
            && self.data[UCSR0A as usize] & 0x80 == 0
        {
            self.data[UDR0 as usize] = self.incoming.pop_front().unwrap_or(0);
            self.data[UCSR0A as usize] |= 0x80;
            self.receive_in = self.byte_time();
        }
        if self.converting > 0 {
            self.converting = self.converting.saturating_sub(cycles);
            if self.converting == 0 {
                self.finish_conversion();
            }
        }
    }

    fn finish_conversion(&mut self) {
        let select = self.data[ADMUX as usize];
        let high_bank = self.data[ADCSRB as usize] & 0x08 != 0 && self.chip.wide;
        let channel = usize::from(select & 0x07) + if high_bank { 8 } else { 0 };
        let value = match select & 0x1f {
            0x1e => 225, // The 1.1 V reference against 5 V.
            0x1f => 0,
            _ => self.analog[channel].min(1023),
        };
        let value = if select & 0x20 != 0 {
            value << 6
        } else {
            value
        };
        let [low, high] = value.to_le_bytes();
        self.data[ADCL as usize] = low;
        self.data[ADCL as usize + 1] = high;
        let control = &mut self.data[ADCSRA as usize];
        *control = (*control & !0x40) | 0x10;
        // Free running starts over by itself.
        if *control & 0x20 != 0 && self.data[ADCSRB as usize] & 7 == 0 {
            let control = self.data[ADCSRA as usize];
            self.data[ADCSRA as usize] |= 0x40;
            self.converting = 13 << (control & 7).max(1);
        }
    }

    fn run_timer(&mut self, index: usize, cycles: u32) {
        let timer = &TIMERS[index];
        let control_b = self.data[timer.control_a as usize + 1];
        let divider = u32::from(timer.dividers[usize::from(control_b & 7)]);
        if divider == 0 {
            return;
        }
        self.prescale[index] += cycles;
        if self.prescale[index] < divider {
            return;
        }
        let ticks = self.prescale[index] / divider;
        self.prescale[index] %= divider;
        let word = |data: &[u8], at: u16| -> u16 {
            let at = at as usize;
            if timer.wide {
                u16::from_le_bytes([data[at], data[at + 1]])
            } else {
                u16::from(data[at])
            }
        };
        let compare_a = word(&self.data, timer.compare_a);
        let compare_b = word(&self.data, timer.compare_b);
        let mode = self.data[timer.control_a as usize] & 3;
        let (top, clear_on_compare) = if timer.wide {
            let capture = word(&self.data, 0x86);
            match (control_b >> 1 & 0x0c) | mode {
                0 => (0xffff, false),
                1 | 5 => (0x00ff, false),
                2 | 6 => (0x01ff, false),
                3 | 7 => (0x03ff, false),
                4 => (compare_a, true),
                12 => (capture, true),
                8 | 10 | 14 => (capture, false),
                _ => (compare_a, false),
            }
        } else {
            match (control_b >> 1 & 4) | mode {
                2 => (compare_a, true),
                5 | 7 => (compare_a, false),
                _ => (0x00ff, false),
            }
        };
        let mut count = word(&self.data, timer.count);
        let mut flags = 0;
        for _ in 0..ticks {
            if count == top {
                count = 0;
                if !clear_on_compare {
                    flags |= 1;
                }
            } else {
                count = count.wrapping_add(1);
                if count == 0 || (!timer.wide && count > 0xff) {
                    count = 0;
                    flags |= 1;
                }
            }
            if count == compare_a {
                flags |= 2;
            }
            if count == compare_b {
                flags |= 4;
            }
        }
        let [low, high] = count.to_le_bytes();
        self.data[timer.count as usize] = low;
        if timer.wide {
            self.data[timer.count as usize + 1] = high;
        }
        self.data[timer.flags as usize] |= flags;
    }

    /// The interrupt to run next. Its flag is cleared where hardware does.
    fn next_interrupt(&mut self) -> Option<u8> {
        let vectors = &self.chip.vectors;
        let mut best: Option<(u8, u16, u8)> = None;
        let mut offer = |vector: u8, address: u16, clear: u8| {
            if best.is_none_or(|(chosen, ..)| vector < chosen) {
                best = Some((vector, address, clear));
            }
        };
        let data = &self.data;
        let get = |address: u16| data[address as usize];
        let external = get(EIFR) & get(EIMSK);
        if external != 0 {
            let bit = external.trailing_zeros() as usize;
            if let Some(vector) = vectors.external.get(bit) {
                offer(*vector, EIFR, 1 << bit);
            }
        }
        let change = get(PCIFR) & get(PCICR);
        if change != 0 {
            let bit = change.trailing_zeros() as usize;
            if let Some(vector) = vectors.pin_change.get(bit) {
                offer(*vector, PCIFR, 1 << bit);
            }
        }
        for (timer, numbers) in TIMERS.iter().zip(&vectors.timers) {
            let raised = get(timer.flags) & get(timer.mask);
            if raised & 7 == 0 {
                continue;
            }
            for (bit, number) in [(2, numbers[0]), (4, numbers[1]), (1, numbers[2])] {
                if raised & bit != 0 {
                    offer(number, timer.flags, bit);
                }
            }
        }
        let serial = get(UCSR0A) & get(UCSR0B);
        if serial & 0x80 != 0 {
            offer(vectors.receive, 0, 0);
        }
        if serial & 0x20 != 0 {
            offer(vectors.register_empty, 0, 0);
        }
        if serial & 0x40 != 0 {
            offer(vectors.transmitted, UCSR0A, 0x40);
        }
        if get(ADCSRA) & 0x18 == 0x18 {
            offer(vectors.adc, ADCSRA, 0x10);
        }
        if get(SPSR) & get(SPCR) & 0x80 != 0 {
            offer(vectors.spi, SPSR, 0x80);
        }
        if get(TWCR) & 0x85 == 0x85 {
            offer(vectors.twi, 0, 0);
        }
        let (vector, address, clear) = best?;
        self.data[address as usize] &= !clear;
        Some(vector)
    }

    fn push(&mut self, value: u8) {
        let stack = self.stack();
        self.write(stack, value);
        self.set_stack(stack.wrapping_sub(1));
    }

    fn pop(&mut self) -> u8 {
        let stack = self.stack().wrapping_add(1);
        self.set_stack(stack);
        self.read(stack)
    }

    fn push_return(&mut self, address: u32) {
        let [low, high, top, _] = address.to_le_bytes();
        self.push(low);
        self.push(high);
        if self.chip.wide {
            self.push(top);
        }
    }

    fn pop_return(&mut self) -> u32 {
        let top = if self.chip.wide { self.pop() } else { 0 };
        let high = self.pop();
        let low = self.pop();
        u32::from_le_bytes([low, high, top, 0])
    }

    fn pair(&self, register: usize) -> u16 {
        u16::from_le_bytes([self.data[register], self.data[register + 1]])
    }

    fn set_pair(&mut self, register: usize, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.data[register] = low;
        self.data[register + 1] = high;
    }

    fn flags(&mut self, mask: u8, value: u8) {
        let status = &mut self.data[SREG as usize];
        *status = (*status & !mask) | (value & mask);
        let sign = (*status & N != 0) != (*status & V != 0);
        *status = (*status & !S) | if sign { S } else { 0 };
    }

    fn flag(&self, bit: u8) -> bool {
        self.data[SREG as usize] & bit != 0
    }

    fn logic(&mut self, result: u8) -> u8 {
        self.flags(Z | N | V, zero(result) | negative(result));
        result
    }

    fn add(&mut self, left: u8, right: u8, carry: bool) -> u8 {
        let result = left.wrapping_add(right).wrapping_add(u8::from(carry));
        let carries = (left & right) | (left & !result) | (right & !result);
        let overflow = (left & right & !result) | (!left & !right & result);
        self.flags(
            C | Z | N | V | H,
            carries >> 7
                | zero(result)
                | negative(result)
                | (overflow >> 7) << 3
                | (carries >> 3 & 1) << 5,
        );
        result
    }

    fn subtract(&mut self, left: u8, right: u8, carry: bool, chained: bool) -> u8 {
        let result = left.wrapping_sub(right).wrapping_sub(u8::from(carry));
        let borrows = (!left & right) | (right & result) | (result & !left);
        let overflow = (left & !right & !result) | (!left & right & result);
        // A chain of bytes is only zero when all of them are.
        let is_zero = if chained {
            zero(result) & self.data[SREG as usize]
        } else {
            zero(result)
        };
        self.flags(
            C | Z | N | V | H,
            borrows >> 7
                | is_zero
                | negative(result)
                | (overflow >> 7) << 3
                | (borrows >> 3 & 1) << 5,
        );
        result
    }

    fn shifted(&mut self, result: u8, carry: u8) -> u8 {
        let flags = carry | zero(result) | negative(result);
        let overflow = (flags & N != 0) != (carry != 0);
        self.flags(C | Z | N | V, flags | if overflow { V } else { 0 });
        result
    }

    fn fetch(&mut self) -> u16 {
        let word = self.flash.get(self.pc as usize).copied();
        self.pc += 1;
        word.unwrap_or(0xffff)
    }

    /// Jump over the next instruction, which may take two words.
    fn skip(&mut self) -> u32 {
        let word = self.fetch();
        let long = word & 0xfc0f == 0x9000 || word & 0xfe0c == 0x940c;
        if long {
            self.pc += 1;
            3
        } else {
            2
        }
    }

    fn program_byte(&mut self, extended: bool, at: u16) -> u8 {
        let bank = if extended && self.chip.wide {
            usize::from(self.data[RAMPZ as usize]) << 16
        } else {
            0
        };
        self.flash_byte(bank | usize::from(at))
    }

    /// Run one instruction, or enter an interrupt.
    pub fn step(&mut self) -> Result<(), Fault> {
        if !std::mem::take(&mut self.settle) && self.flag(I) {
            if let Some(vector) = self.next_interrupt() {
                self.push_return(self.pc);
                self.data[SREG as usize] &= !I;
                self.pc = u32::from(vector) * 2;
                self.pass(4);
                return Ok(());
            }
        }
        if self.stack() < 0x100 && self.data[SPL as usize + 1] == 0 && self.cycles > 64 {
            return Err(Fault::StackOverflow);
        }
        let cycles = self.execute()?;
        self.pass(cycles);
        Ok(())
    }

    fn pass(&mut self, cycles: u32) {
        self.cycles += u64::from(cycles);
        self.run_parts(cycles);
    }

    fn execute(&mut self) -> Result<u32, Fault> {
        let start = self.pc;
        let op = self.fetch();
        let d = usize::from(op >> 4 & 0x1f);
        let r = usize::from((op & 0x0f) | (op >> 5 & 0x10));
        let high = 16 + usize::from(op >> 4 & 0x0f);
        let k = ((op >> 4 & 0xf0) | (op & 0x0f)) as u8;
        let (left, right) = (self.data[d], self.data[r]);
        let carry = self.flag(C);
        match op >> 12 {
            0x0 => match op >> 10 & 3 {
                0 => match op >> 8 & 3 {
                    0 if op == 0 => {}
                    1 => {
                        let from = usize::from(op & 0x0f) * 2;
                        let value = self.pair(from);
                        self.set_pair(usize::from(op >> 4 & 0x0f) * 2, value);
                    }
                    2 => {
                        let (a, b) = (
                            self.data[high] as i8,
                            self.data[16 + usize::from(op & 15)] as i8,
                        );
                        self.product((i16::from(a) * i16::from(b)) as u16, false);
                        return Ok(2);
                    }
                    3 => {
                        let a = self.data[16 + usize::from(op >> 4 & 7)];
                        let b = self.data[16 + usize::from(op & 7)];
                        let signed = |value: u8| i32::from(value as i8);
                        let (value, doubled) = match (op >> 7 & 1, op >> 3 & 1) {
                            (0, 0) => (signed(a) * i32::from(b), false),
                            (0, _) => (i32::from(a) * i32::from(b), true),
                            (_, 0) => (signed(a) * signed(b), true),
                            _ => (signed(a) * i32::from(b), true),
                        };
                        self.product(value as u16, doubled);
                        return Ok(2);
                    }
                    _ => return Err(Fault::UnknownInstruction(start * 2)),
                },
                1 => {
                    self.subtract(left, right, carry, true);
                }
                2 => self.data[d] = self.subtract(left, right, carry, true),
                _ => self.data[d] = self.add(left, right, false),
            },
            0x1 => match op >> 10 & 3 {
                0 => {
                    if left == right {
                        return Ok(self.skip());
                    }
                }
                1 => {
                    self.subtract(left, right, false, false);
                }
                2 => self.data[d] = self.subtract(left, right, false, false),
                _ => self.data[d] = self.add(left, right, carry),
            },
            0x2 => {
                let value = match op >> 10 & 3 {
                    0 => self.logic(left & right),
                    1 => self.logic(left ^ right),
                    2 => self.logic(left | right),
                    _ => right,
                };
                self.data[d] = value;
            }
            0x3 => {
                self.subtract(self.data[high], k, false, false);
            }
            0x4 => self.data[high] = self.subtract(self.data[high], k, carry, true),
            0x5 => self.data[high] = self.subtract(self.data[high], k, false, false),
            0x6 => self.data[high] = self.logic(self.data[high] | k),
            0x7 => self.data[high] = self.logic(self.data[high] & k),
            0x8 | 0xa => {
                let offset = (op & 7) | (op >> 7 & 0x18) | (op >> 8 & 0x20);
                let base = self.pair(if op & 8 != 0 { 28 } else { 30 });
                let address = base.wrapping_add(offset);
                if op & 0x200 != 0 {
                    self.write(address, left);
                } else {
                    self.data[d] = self.read(address);
                }
                return Ok(2);
            }
            0x9 => return self.execute_nine(op, d, start),
            0xb => {
                let address = ((op & 0x0f) | (op >> 5 & 0x30)) + 0x20;
                if op & 0x800 != 0 {
                    self.write(address, left);
                } else {
                    self.data[d] = self.read(address);
                }
            }
            0xc | 0xd => {
                let offset = i32::from((op << 4) as i16 >> 4);
                if op >> 12 == 0xd {
                    self.push_return(self.pc);
                }
                self.pc = self.pc.wrapping_add_signed(offset);
                return Ok(match (op >> 12, self.chip.wide) {
                    (0xc, _) => 2,
                    (_, false) => 3,
                    _ => 4,
                });
            }
            0xe => self.data[high] = k,
            _ => {
                let bit = op & 7;
                match op >> 10 & 3 {
                    direction @ (0 | 1) => {
                        let set = self.flag(1 << bit);
                        if set == (direction == 0) {
                            let offset = i32::from((op << 6) as i16 >> 9);
                            self.pc = self.pc.wrapping_add_signed(offset);
                            return Ok(2);
                        }
                    }
                    2 if op & 0x200 == 0 => {
                        let value = u8::from(self.flag(T)) << bit;
                        self.data[d] = (left & !(1 << bit)) | value;
                    }
                    2 => {
                        let value = if left >> bit & 1 == 1 { T } else { 0 };
                        self.flags(T, value);
                    }
                    _ if op == 0xffff => return Err(Fault::EmptyFlash(start * 2)),
                    _ => {
                        let set = left >> bit & 1 == 1;
                        if set == (op & 0x200 != 0) {
                            return Ok(self.skip());
                        }
                    }
                }
            }
        }
        Ok(1)
    }

    fn product(&mut self, value: u16, doubled: bool) {
        let carry = (value >> 15) as u8;
        let value = if doubled { value << 1 } else { value };
        self.set_pair(0, value);
        self.flags(C | Z, carry | if value == 0 { Z } else { 0 });
    }

    /// Everything that starts with 1001.
    fn execute_nine(&mut self, op: u16, d: usize, start: u32) -> Result<u32, Fault> {
        let left = self.data[d];
        let unknown = Err(Fault::UnknownInstruction(start * 2));
        match op >> 9 & 7 {
            0 | 1 => {
                let store = op & 0x200 != 0;
                let (pointer, change) = match op & 0x0f {
                    0 => {
                        let address = self.fetch();
                        if store {
                            self.write(address, left);
                        } else {
                            self.data[d] = self.read(address);
                        }
                        return Ok(2);
                    }
                    1 => (30, 1),
                    2 => (30, -1),
                    9 => (28, 1),
                    10 => (28, -1),
                    12 => (26, 0),
                    13 => (26, 1),
                    14 => (26, -1),
                    15 if store => {
                        self.push(left);
                        return Ok(2);
                    }
                    15 => {
                        self.data[d] = self.pop();
                        return Ok(2);
                    }
                    kind @ 4..=7 if !store => {
                        let at = self.pair(30);
                        self.data[d] = self.program_byte(kind >= 6, at);
                        if kind & 1 == 1 {
                            self.advance_program_pointer(kind >= 6, at);
                        }
                        return Ok(3);
                    }
                    _ => return unknown,
                };
                let mut address = self.pair(pointer);
                if change < 0 {
                    address = address.wrapping_sub(1);
                    self.set_pair(pointer, address);
                }
                if store {
                    self.write(address, left);
                } else {
                    self.data[d] = self.read(address);
                }
                if change > 0 {
                    self.set_pair(pointer, address.wrapping_add(1));
                }
                return Ok(2);
            }
            2 => return self.execute_single(op, d, start),
            3 => {
                let register = 24 + usize::from(op >> 4 & 3) * 2;
                let amount = (op & 0x0f) | (op >> 2 & 0x30);
                let before = self.pair(register);
                let adding = op & 0x100 == 0;
                let after = if adding {
                    before.wrapping_add(amount)
                } else {
                    before.wrapping_sub(amount)
                };
                self.set_pair(register, after);
                let (carry, overflow) = if adding {
                    (!after & before, after & !before)
                } else {
                    (after & !before, !after & before)
                };
                let mut flags = (carry >> 15) as u8 | ((overflow >> 15) as u8) << 3;
                flags |= if after == 0 { Z } else { 0 };
                flags |= if after & 0x8000 != 0 { N } else { 0 };
                self.flags(C | Z | N | V, flags);
                return Ok(2);
            }
            4 | 5 => {
                let address = (op >> 3 & 0x1f) + 0x20;
                let bit = 1 << (op & 7);
                match op >> 8 & 3 {
                    0 | 2 => {
                        // On PIN and flag registers only the named bit counts.
                        let value = self.peek(address);
                        let flags = matches!(address, PCIFR | EIFR | 0x35 | 0x36 | 0x37);
                        let pin = self.chip.ports.iter().any(|port| port.1 == address);
                        let set = op & 0x200 != 0;
                        if set && (flags || pin) {
                            self.write(address, bit);
                        } else if set {
                            self.write(address, value | bit);
                        } else if !flags && !pin {
                            self.write(address, value & !bit);
                        }
                        return Ok(2);
                    }
                    kind => {
                        let set = self.read(address) & bit != 0;
                        if set == (kind == 3) {
                            return Ok(self.skip());
                        }
                    }
                }
            }
            _ => {
                let r = usize::from((op & 0x0f) | (op >> 5 & 0x10));
                self.product(u16::from(left) * u16::from(self.data[r]), false);
                return Ok(2);
            }
        }
        Ok(1)
    }

    fn advance_program_pointer(&mut self, extended: bool, at: u16) {
        let next = at.wrapping_add(1);
        self.set_pair(30, next);
        if extended && next == 0 {
            self.data[RAMPZ as usize] = self.data[RAMPZ as usize].wrapping_add(1);
        }
    }

    /// One-register operations, jumps, returns and flags.
    fn execute_single(&mut self, op: u16, d: usize, start: u32) -> Result<u32, Fault> {
        let left = self.data[d];
        let wide = self.chip.wide;
        let extra = u32::from(wide);
        match op & 0x0f {
            0 => {
                self.data[d] = !left;
                self.logic(!left);
                self.flags(C, C);
            }
            1 => self.data[d] = self.subtract(0, left, false, false),
            2 => self.data[d] = left.rotate_left(4),
            3 => {
                let result = left.wrapping_add(1);
                self.data[d] = self.logic(result);
                self.flags(V, if result == 0x80 { V } else { 0 });
            }
            5 => self.data[d] = self.shifted(left >> 1 | left & 0x80, left & 1),
            6 => self.data[d] = self.shifted(left >> 1, left & 1),
            7 => {
                let carry = u8::from(self.flag(C)) << 7;
                self.data[d] = self.shifted(left >> 1 | carry, left & 1);
            }
            10 => {
                let result = left.wrapping_sub(1);
                self.data[d] = self.logic(result);
                self.flags(V, if result == 0x7f { V } else { 0 });
            }
            12..=15 => {
                let bits = u32::from(op >> 3 & 0x3e | op & 1);
                let target = bits << 16 | u32::from(self.fetch());
                if op & 2 != 0 {
                    self.push_return(self.pc);
                    self.pc = target;
                    return Ok(4 + extra);
                }
                self.pc = target;
                return Ok(3);
            }
            8 => match op >> 4 & 0x1f {
                bit @ 0..=15 => {
                    let mask = 1 << (bit & 7);
                    let set = bit < 8;
                    if mask == I && set && !self.flag(I) {
                        self.settle = true;
                    }
                    let status = &mut self.data[SREG as usize];
                    if set {
                        *status |= mask;
                    } else {
                        *status &= !mask;
                    }
                }
                0x10 | 0x11 => {
                    self.pc = self.pop_return();
                    if op & 0x10 != 0 {
                        self.data[SREG as usize] |= I;
                        self.settle = true;
                    }
                    return Ok(4 + extra);
                }
                // sleep, break, wdr and spm have nothing to do here.
                0x18..=0x1a | 0x1e | 0x1f => {}
                kind @ (0x1c | 0x1d) => {
                    self.data[0] = self.program_byte(kind == 0x1d, self.pair(30));
                    return Ok(3);
                }
                _ => return Err(Fault::UnknownInstruction(start * 2)),
            },
            9 => {
                let bank = if op & 0x10 != 0 && wide {
                    u32::from(self.data[EIND as usize]) << 16
                } else {
                    0
                };
                let target = bank | u32::from(self.pair(30));
                if op & 0x100 != 0 {
                    self.push_return(self.pc);
                    self.pc = target;
                    return Ok(3 + extra);
                }
                self.pc = target;
                return Ok(2);
            }
            _ => return Err(Fault::UnknownInstruction(start * 2)),
        }
        Ok(1)
    }
}

fn zero(value: u8) -> u8 {
    if value == 0 {
        Z
    } else {
        0
    }
}

fn negative(value: u8) -> u8 {
    if value & 0x80 != 0 {
        N
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(program: &[u16], steps: usize) -> Machine {
        let mut machine = Machine::new(Chip::named("atmega328p").unwrap());
        let bytes: Vec<u8> = program.iter().flat_map(|word| word.to_le_bytes()).collect();
        machine.load(0, &bytes);
        for _ in 0..steps {
            machine.step().unwrap();
        }
        machine
    }

    #[test]
    fn arithmetic_carries_across_bytes() {
        // ldi r24,0xff; ldi r25,0x7f; adiw r24,1; subi r24,1; sbci r25,0
        let machine = run(&[0xef8f, 0xe79f, 0x9601, 0x5081, 0x4090], 5);
        assert_eq!(machine.pair(24), 0x7fff);
        assert!(machine.flag(V) && !machine.flag(C) && !machine.flag(N));
        // ldi r24,0x00; ldi r25,0x01; subi r24,1; sbci r25,0: 0x00ff, not zero.
        let machine = run(&[0xe080, 0xe091, 0x5081, 0x4090], 4);
        assert_eq!(machine.pair(24), 0x00ff);
        assert!(!machine.flag(Z) && !machine.flag(C));
    }

    #[test]
    fn calls_return_and_skips_jump_over_long_instructions() {
        // rcall +2; ldi r16,1; rjmp -1; sbrc r1,0; jmp 0; ret
        let program = [0xd002, 0xe001, 0xcfff, 0xfc10, 0x940c, 0x0000, 0x9508];
        let mut machine = run(&program, 1);
        assert_eq!(machine.stack(), machine.chip.ram_end - 2);
        for _ in 0..3 {
            machine.step().unwrap();
        }
        assert_eq!((machine.data[16], machine.stack()), (1, 0x08ff));
    }

    #[test]
    fn empty_flash_is_reported() {
        let mut machine = run(&[0x0000], 1);
        assert_eq!(machine.step(), Err(Fault::EmptyFlash(2)));
    }

    #[test]
    fn an_undriven_input_follows_its_pull_up() {
        let mut machine = Machine::new(Chip::named("atmega328p").unwrap());
        assert_eq!(machine.pin(2), (false, false));
        machine.write(0x2b, 0x04);
        assert_eq!(machine.pin(2), (false, true));
        machine.drive(2, Some(false));
        assert_eq!(machine.pin(2), (false, false));
        machine.write(0x2a, 0x04);
        assert_eq!(machine.pin(2), (true, true));
    }
}
