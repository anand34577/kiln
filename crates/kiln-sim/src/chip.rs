//! The chips the simulator knows, and where each keeps its interrupt vectors.

/// Interrupt numbers, as in avr-libc's `__vector_N`.
#[derive(Debug)]
pub(crate) struct Vectors {
    pub external: &'static [u8],
    pub pin_change: [u8; 3],
    /// Compare A, compare B and overflow, for timers 0, 1 and 2.
    pub timers: [[u8; 3]; 3],
    pub spi: u8,
    pub receive: u8,
    pub register_empty: u8,
    pub transmitted: u8,
    pub adc: u8,
    pub twi: u8,
}

#[derive(Debug)]
pub struct Chip {
    pub name: &'static str,
    pub(crate) flash: usize,
    /// The last data address.
    pub(crate) ram_end: u16,
    pub(crate) eeprom: usize,
    /// Return addresses take three bytes on chips with more than 128 KB.
    pub(crate) wide: bool,
    pub(crate) vectors: Vectors,
    /// Port letter and address of its PIN register; DDR and PORT follow it.
    pub(crate) ports: &'static [(char, u16)],
    /// The pins behind INT0, INT1 and so on.
    pub(crate) external_pins: &'static [(char, u8)],
    /// The ports behind the three pin change interrupts, when a whole port is.
    pub(crate) change_ports: [Option<char>; 3],
    /// Arduino pin numbers in order, as port and bit.
    pins: &'static [(char, u8)],
    /// The pin number of A0.
    pub first_analog: u8,
}

static ATMEGA328P: Chip = Chip {
    name: "atmega328p",
    flash: 0x8000,
    ram_end: 0x08ff,
    eeprom: 1024,
    wide: false,
    vectors: Vectors {
        external: &[1, 2],
        pin_change: [3, 4, 5],
        timers: [[14, 15, 16], [11, 12, 13], [7, 8, 9]],
        spi: 17,
        receive: 18,
        register_empty: 19,
        transmitted: 20,
        adc: 21,
        twi: 24,
    },
    ports: &[('B', 0x23), ('C', 0x26), ('D', 0x29)],
    external_pins: &[('D', 2), ('D', 3)],
    change_ports: [Some('B'), Some('C'), Some('D')],
    pins: &[
        ('D', 0),
        ('D', 1),
        ('D', 2),
        ('D', 3),
        ('D', 4),
        ('D', 5),
        ('D', 6),
        ('D', 7),
        ('B', 0),
        ('B', 1),
        ('B', 2),
        ('B', 3),
        ('B', 4),
        ('B', 5),
        ('C', 0),
        ('C', 1),
        ('C', 2),
        ('C', 3),
        ('C', 4),
        ('C', 5),
    ],
    first_analog: 14,
};

static ATMEGA2560: Chip = Chip {
    name: "atmega2560",
    flash: 0x4_0000,
    ram_end: 0x21ff,
    eeprom: 4096,
    wide: true,
    vectors: Vectors {
        external: &[1, 2, 3, 4, 5, 6, 7, 8],
        pin_change: [9, 10, 11],
        timers: [[21, 22, 23], [17, 18, 20], [13, 14, 15]],
        spi: 24,
        receive: 25,
        register_empty: 26,
        transmitted: 27,
        adc: 29,
        twi: 39,
    },
    ports: &[
        ('A', 0x20),
        ('B', 0x23),
        ('C', 0x26),
        ('D', 0x29),
        ('E', 0x2c),
        ('F', 0x2f),
        ('G', 0x32),
        ('H', 0x100),
        ('J', 0x103),
        ('K', 0x106),
        ('L', 0x109),
    ],
    external_pins: &[
        ('D', 0),
        ('D', 1),
        ('D', 2),
        ('D', 3),
        ('E', 4),
        ('E', 5),
        ('E', 6),
        ('E', 7),
    ],
    change_ports: [Some('B'), None, Some('K')],
    pins: &[
        ('E', 0),
        ('E', 1),
        ('E', 4),
        ('E', 5),
        ('G', 5),
        ('E', 3),
        ('H', 3),
        ('H', 4),
        ('H', 5),
        ('H', 6),
        ('B', 4),
        ('B', 5),
        ('B', 6),
        ('B', 7),
        ('J', 1),
        ('J', 0),
        ('H', 1),
        ('H', 0),
        ('D', 3),
        ('D', 2),
        ('D', 1),
        ('D', 0),
        ('A', 0),
        ('A', 1),
        ('A', 2),
        ('A', 3),
        ('A', 4),
        ('A', 5),
        ('A', 6),
        ('A', 7),
        ('C', 7),
        ('C', 6),
        ('C', 5),
        ('C', 4),
        ('C', 3),
        ('C', 2),
        ('C', 1),
        ('C', 0),
        ('D', 7),
        ('G', 2),
        ('G', 1),
        ('G', 0),
        ('L', 7),
        ('L', 6),
        ('L', 5),
        ('L', 4),
        ('L', 3),
        ('L', 2),
        ('L', 1),
        ('L', 0),
        ('B', 3),
        ('B', 2),
        ('B', 1),
        ('B', 0),
        ('F', 0),
        ('F', 1),
        ('F', 2),
        ('F', 3),
        ('F', 4),
        ('F', 5),
        ('F', 6),
        ('F', 7),
        ('K', 0),
        ('K', 1),
        ('K', 2),
        ('K', 3),
        ('K', 4),
        ('K', 5),
        ('K', 6),
        ('K', 7),
    ],
    first_analog: 54,
};

pub const CHIPS: [&Chip; 2] = [&ATMEGA328P, &ATMEGA2560];

impl Chip {
    pub fn named(name: &str) -> Option<&'static Self> {
        CHIPS
            .into_iter()
            .find(|chip| chip.name.eq_ignore_ascii_case(name))
    }

    pub fn pin_count(&self) -> usize {
        self.pins.len()
    }

    /// The PIN register and bit of an Arduino pin.
    pub(crate) fn pin(&self, number: usize) -> Option<(u16, u8)> {
        let (port, bit) = *self.pins.get(number)?;
        Some((self.port(port)?, bit))
    }

    pub(crate) fn port(&self, letter: char) -> Option<u16> {
        self.ports
            .iter()
            .find(|(name, _)| *name == letter)
            .map(|(_, address)| *address)
    }
}
