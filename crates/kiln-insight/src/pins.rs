//! Which board pins a sketch uses, and where that will not work.

use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

use regex::Regex;
use serde::Serialize;

use crate::{source::mask, SourceFile};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Chip {
    Atmega328,
    Atmega2560,
    Atmega32u4,
    Esp32,
    Esp8266,
    Rp2040,
}

/// A board whose headers are known, seen from above with the USB plug at the top.
#[derive(Debug)]
pub struct Board {
    pub name: &'static str,
    chip: Chip,
    pub left: &'static [&'static str],
    pub right: &'static [&'static str],
}

const UNO_LEFT: &[&str] = &[
    "IOREF", "RESET", "3V3", "5V", "GND", "GND", "VIN", "A0", "A1", "A2", "A3", "A4", "A5",
];
const UNO_RIGHT: &[&str] = &[
    "SCL", "SDA", "AREF", "GND", "13", "12", "11", "10", "9", "8", "7", "6", "5", "4", "3", "2",
    "1", "0",
];

static UNO: Board = Board {
    name: "Arduino UNO",
    chip: Chip::Atmega328,
    left: UNO_LEFT,
    right: UNO_RIGHT,
};
static NANO: Board = Board {
    name: "Arduino Nano",
    chip: Chip::Atmega328,
    left: &[
        "13", "3V3", "AREF", "A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7", "5V", "RESET", "GND",
        "VIN",
    ],
    right: &[
        "12", "11", "10", "9", "8", "7", "6", "5", "4", "3", "2", "GND", "RESET", "0", "1",
    ],
};
static LEONARDO: Board = Board {
    name: "Arduino Leonardo",
    chip: Chip::Atmega32u4,
    left: UNO_LEFT,
    right: UNO_RIGHT,
};
static MEGA: Board = Board {
    name: "Arduino Mega 2560",
    chip: Chip::Atmega2560,
    left: &[
        "IOREF", "RESET", "3V3", "5V", "GND", "GND", "VIN", "A0", "A1", "A2", "A3", "A4", "A5",
        "A6", "A7", "A8", "A9", "A10", "A11", "A12", "A13", "A14", "A15", "22", "24", "26", "28",
        "30", "32", "34", "36", "38", "40", "42", "44", "46", "48", "50", "52",
    ],
    right: &[
        "AREF", "GND", "13", "12", "11", "10", "9", "8", "7", "6", "5", "4", "3", "2", "1", "0",
        "14", "15", "16", "17", "18", "19", "20", "21", "23", "25", "27", "29", "31", "33", "35",
        "37", "39", "41", "43", "45", "47", "49", "51", "53",
    ],
};
static ESP32: Board = Board {
    name: "ESP32 DevKit, 38 pins",
    chip: Chip::Esp32,
    left: &[
        "3V3", "EN", "36", "39", "34", "35", "32", "33", "25", "26", "27", "14", "12", "GND", "13",
        "9", "10", "11", "5V",
    ],
    right: &[
        "GND", "23", "22", "1", "3", "21", "GND", "19", "18", "5", "17", "16", "4", "0", "2", "15",
        "8", "7", "6",
    ],
};
static NODEMCU: Board = Board {
    name: "NodeMCU (ESP8266)",
    chip: Chip::Esp8266,
    left: &[
        "A0", "RSV", "RSV", "10", "9", "8", "11", "7", "6", "GND", "3V3", "EN", "RST", "GND", "VIN",
    ],
    right: &[
        "D0", "D1", "D2", "D3", "D4", "3V3", "GND", "D5", "D6", "D7", "D8", "RX", "TX", "GND",
        "3V3",
    ],
};
static PICO: Board = Board {
    name: "Raspberry Pi Pico",
    chip: Chip::Rp2040,
    left: &[
        "0", "1", "GND", "2", "3", "4", "5", "GND", "6", "7", "8", "9", "GND", "10", "11", "12",
        "13", "GND", "14", "15",
    ],
    right: &[
        "VBUS", "VSYS", "GND", "3V3_EN", "3V3", "AREF", "28", "GND", "27", "26", "RUN", "22",
        "GND", "21", "20", "19", "18", "GND", "17", "16",
    ],
};

/// The board for an FQBN such as `arduino:avr:uno` or a PlatformIO board ID.
pub fn board(id: &str) -> Option<&'static Board> {
    let id = id.to_ascii_lowercase();
    let name = id.split(':').nth(2).unwrap_or(&id);
    let is = |names: &[&str]| names.contains(&name);
    // Board identifiers are vendor-defined. A name containing ESP32 says
    // nothing about its physical header layout or even its chip generation.
    if id.split(':').nth(1) == Some("esp32") {
        return (name == "esp32").then_some(&ESP32);
    }
    if is(&["uno", "unomini", "diecimila"]) {
        Some(&UNO)
    } else if is(&["nano", "mini", "pro"]) || name.starts_with("nanoatmega") {
        Some(&NANO)
    } else if is(&["mega", "megaadk", "megaatmega2560", "megaadk2560"]) {
        Some(&MEGA)
    } else if is(&["leonardo", "micro", "promicro", "sparkfun_promicro16"]) {
        Some(&LEONARDO)
    } else if is(&["esp32", "esp32dev", "nodemcu-32s"]) {
        Some(&ESP32)
    } else if is(&["nodemcu", "nodemcuv2", "d1_mini", "d1", "esp12e"])
        && (id.starts_with("esp8266") || !id.contains(':'))
    {
        Some(&NODEMCU)
    } else if is(&["pico", "picow", "rpipico", "rpipicow"]) {
        Some(&PICO)
    } else {
        None
    }
}

/// The `board` of a PlatformIO environment, with `[env]` as the fallback.
pub fn platformio_board(ini: &str, environment: &str) -> Option<String> {
    let wanted = format!("[env:{environment}]");
    let (mut section, mut shared, mut own) = (String::new(), None, None);
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.to_owned();
        } else if let Some((key, value)) = line.split_once('=') {
            if key.trim() == "board" {
                let value = value.split([';', '#']).next().unwrap_or("").trim();
                if section == wanted {
                    own = Some(value.to_owned());
                } else if section == "[env]" {
                    shared = Some(value.to_owned());
                }
            }
        }
    }
    own.or(shared)
}

/// What a pin can do.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Abilities {
    pub pwm: bool,
    pub analog: bool,
    pub interrupt: bool,
    pub input_only: bool,
    /// Wired to the chip's own flash memory, so not free to use.
    pub flash: bool,
    /// The level on this pin at power-up decides how an ESP starts.
    pub boot: bool,
    /// A second job, for example `SDA` or `TX`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
}

const ESP8266_D: [u8; 9] = [16, 5, 4, 0, 2, 14, 12, 13, 15];

impl Board {
    /// The GPIO number behind a header label or a core's pin name.
    pub fn number(&self, name: &str) -> Option<u8> {
        if let Ok(number) = name.parse::<u8>() {
            return self.exists(number).then_some(number);
        }
        if let Some(number) = name
            .strip_prefix("GPIO_NUM_")
            .or_else(|| name.strip_prefix("GPIO"))
        {
            return number.parse().ok().filter(|number| self.exists(*number));
        }
        let index = |prefix: char| name.strip_prefix(prefix)?.parse::<usize>().ok();
        if let Some(index) = index('A') {
            let pins: &[u8] = match self.chip {
                Chip::Atmega328 => &[14, 15, 16, 17, 18, 19, 20, 21],
                Chip::Atmega32u4 => &[18, 19, 20, 21, 22, 23],
                Chip::Atmega2560 => return (index < 16).then(|| 54 + index as u8),
                Chip::Esp32 => &[36, 37, 38, 39, 32, 33, 34, 35],
                Chip::Esp8266 => &[17],
                Chip::Rp2040 => &[26, 27, 28],
            };
            return pins.get(index).copied().filter(|pin| self.exists(*pin));
        }
        if self.chip == Chip::Esp8266 {
            if let Some(index) = index('D') {
                return ESP8266_D.get(index).copied();
            }
        }
        if name == "LED_BUILTIN" {
            return Some(match self.chip {
                Chip::Atmega328 | Chip::Atmega2560 | Chip::Atmega32u4 => 13,
                Chip::Esp32 | Chip::Esp8266 => 2,
                Chip::Rp2040 => 25,
            });
        }
        (0..=69).find(|number| self.role(*number) == Some(name))
    }

    /// How people refer to a pin on this board.
    pub fn label(&self, number: u8) -> String {
        let analog = |first: u8| format!("A{}", number - first);
        match (self.chip, number) {
            (Chip::Atmega328, 14..=21) => analog(14),
            (Chip::Atmega32u4, 18..=23) => analog(18),
            (Chip::Atmega2560, 54..=69) => analog(54),
            (Chip::Esp8266, 17) => "A0".into(),
            (Chip::Esp8266, _) => ESP8266_D
                .iter()
                .position(|pin| *pin == number)
                .map_or_else(|| format!("GPIO{number}"), |index| format!("D{index}")),
            (Chip::Esp32, _) => format!("GPIO{number}"),
            (Chip::Rp2040, _) => format!("GP{number}"),
            _ => number.to_string(),
        }
    }

    fn exists(&self, number: u8) -> bool {
        match self.chip {
            // Only the Nano brings out A6 and A7.
            Chip::Atmega328 => number <= if self.name == NANO.name { 21 } else { 19 },
            Chip::Atmega32u4 => number <= 30,
            Chip::Atmega2560 => number <= 69,
            Chip::Esp32 => !matches!(number, 20 | 24 | 28..=31 | 40..),
            Chip::Esp8266 => number <= 17,
            Chip::Rp2040 => number <= 29,
        }
    }

    fn role(&self, number: u8) -> Option<&'static str> {
        let table: &[(u8, &'static str)] = match self.chip {
            Chip::Atmega328 => &[
                (0, "RX"),
                (1, "TX"),
                (10, "SS"),
                (11, "MOSI"),
                (12, "MISO"),
                (13, "SCK"),
                (18, "SDA"),
                (19, "SCL"),
            ],
            Chip::Atmega32u4 => &[(0, "RX1"), (1, "TX1"), (2, "SDA"), (3, "SCL")],
            Chip::Atmega2560 => &[
                (0, "RX"),
                (1, "TX"),
                (14, "TX3"),
                (15, "RX3"),
                (16, "TX2"),
                (17, "RX2"),
                (18, "TX1"),
                (19, "RX1"),
                (20, "SDA"),
                (21, "SCL"),
                (50, "MISO"),
                (51, "MOSI"),
                (52, "SCK"),
                (53, "SS"),
            ],
            Chip::Esp32 => &[
                (1, "TX"),
                (3, "RX"),
                (5, "SS"),
                (18, "SCK"),
                (19, "MISO"),
                (21, "SDA"),
                (22, "SCL"),
                (23, "MOSI"),
            ],
            Chip::Esp8266 => &[
                (1, "TX"),
                (3, "RX"),
                (4, "SDA"),
                (5, "SCL"),
                (12, "MISO"),
                (13, "MOSI"),
                (14, "SCK"),
                (15, "SS"),
            ],
            Chip::Rp2040 => &[
                (0, "TX1"),
                (1, "RX1"),
                (4, "SDA"),
                (5, "SCL"),
                (16, "MISO"),
                (17, "SS"),
                (18, "SCK"),
                (19, "MOSI"),
            ],
        };
        table
            .iter()
            .find(|(pin, _)| *pin == number)
            .map(|(_, role)| *role)
    }

    pub fn abilities(&self, number: u8) -> Abilities {
        let mut can = Abilities {
            role: self.role(number),
            ..Default::default()
        };
        match self.chip {
            Chip::Atmega328 => {
                can.pwm = matches!(number, 3 | 5 | 6 | 9..=11);
                can.analog = number >= 14;
                can.interrupt = matches!(number, 2 | 3);
                can.input_only = number >= 20;
            }
            Chip::Atmega32u4 => {
                can.pwm = matches!(number, 3 | 5 | 6 | 9 | 10 | 11 | 13);
                can.analog = matches!(number, 4 | 6 | 8 | 9 | 10 | 12 | 18..=23);
                can.interrupt = matches!(number, 0..=3 | 7);
            }
            Chip::Atmega2560 => {
                can.pwm = matches!(number, 2..=13 | 44..=46);
                can.analog = number >= 54;
                can.interrupt = matches!(number, 2 | 3 | 18..=21);
            }
            Chip::Esp32 => {
                can.input_only = number >= 34;
                can.flash = matches!(number, 6..=11);
                can.boot = matches!(number, 0 | 2 | 5 | 12 | 15);
                can.pwm = !can.input_only;
                can.interrupt = true;
                can.analog = matches!(number, 0 | 2 | 4 | 12..=15 | 25..=27 | 32..=39);
            }
            Chip::Esp8266 => {
                can.flash = matches!(number, 6..=11);
                can.boot = matches!(number, 0 | 2 | 15);
                can.analog = number == 17;
                can.input_only = number == 17;
                can.pwm = number < 16;
                can.interrupt = number < 16;
            }
            Chip::Rp2040 => {
                can.pwm = true;
                can.interrupt = true;
                can.analog = matches!(number, 26..=29);
            }
        }
        can
    }

    fn is_avr(&self) -> bool {
        matches!(
            self.chip,
            Chip::Atmega328 | Chip::Atmega2560 | Chip::Atmega32u4
        )
    }
}

/// One place in the code that uses a pin.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Site {
    pub path: String,
    pub line: usize,
    /// The call or object, for example `digitalWrite`.
    pub call: String,
    /// The pin as written in the code.
    pub pin: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct PinUse {
    pub number: u8,
    /// The pin's name on the board, for example `A0`.
    pub label: String,
    /// What the sketch calls it, for example `LED_PIN`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How it is used: `output`, `input`, `PWM`, `analog input`, `I2C`…
    pub modes: Vec<String>,
    pub sites: Vec<Site>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// This cannot work.
    Error,
    /// This is likely to misbehave.
    Warning,
    /// Good to know.
    Note,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PinIssue {
    pub level: Level,
    /// The pin it is about.
    pub pin: u8,
    pub message: String,
    pub path: String,
    pub line: usize,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PinReport {
    /// The board this was checked against, when its pins are known.
    pub board: Option<&'static str>,
    pub pins: Vec<PinUse>,
    pub issues: Vec<PinIssue>,
    /// Pins worked out while the sketch runs, which a scan cannot follow.
    pub unresolved: Vec<Site>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static DEFINE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?m)^[ \t]*#[ \t]*define[ \t]+(\w+)[ \t]+\(?(\w+)\)?[ \t]*\r?$"));
static CONSTANT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"\b(const(?:expr)?\s+)?(?:static\s+)?(const(?:expr)?\s+)?(?:unsigned\s+)?(?:int|byte|char|short|long|auto|u?int(?:8|16|32)_t|pin_size_t|gpio_num_t)\s+(const\s+)?(\w+)\s*(?:=\s*|\{\s*)(\w+)\s*[;,}]",
    )
});
static ARRAY: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"\b(?:int|byte|char|short|long|u?int(?:8|16|32)_t|pin_size_t)\s+(?:const\s+)?(\w+)\s*\[[^\]]*\]\s*=\s*\{([^}]*)\}",
    )
});
static CALL: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"\b(pinMode|digitalWrite|digitalRead|digitalToggle|analogRead|analogWrite|attachInterrupt|tone|noTone|pulseIn|pulseInLong|shiftOut|shiftIn|ledcAttachPin|ledcAttachChannel|ledcAttach|touchRead|dacWrite|\w+\.attach)\s*\(",
    )
});
static OBJECT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"\b(SoftwareSerial|DHT|OneWire|NewPing|LiquidCrystal|Stepper|RF24|MFRC522|Adafruit_NeoPixel|IRrecv|IRsend|Ultrasonic|TM1637Display)\s+(\w+)\s*\(",
    )
});
static FASTLED: LazyLock<Regex> = LazyLock::new(|| regex(r"addLeds\s*<\s*\w+\s*,\s*(\w+)\s*[,>]"));
static BUS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(Serial[1-3]?|Wire|SPI)\s*\.\s*begin\s*\("));

/// Which constructor arguments are pins.
fn object_pins(kind: &str, count: usize) -> &'static [usize] {
    match kind {
        "SoftwareSerial" | "NewPing" | "RF24" | "MFRC522" | "Ultrasonic" | "TM1637Display" => {
            &[0, 1]
        }
        "Adafruit_NeoPixel" => &[1],
        "Stepper" if count >= 5 => &[1, 2, 3, 4],
        "Stepper" => &[1, 2],
        "LiquidCrystal" if count == 6 => &[0, 1, 2, 3, 4, 5],
        "LiquidCrystal" => &[0, 1],
        _ => &[0],
    }
}

/// The arguments of a call whose `(` sits just before `start`.
fn arguments(text: &str, start: usize) -> Vec<String> {
    let (mut depth, mut current, mut found) = (0, String::new(), Vec::new());
    for character in text[start..].chars() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => break,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                found.push(std::mem::take(&mut current).trim().to_owned());
                continue;
            }
            // A statement ended without the bracket: the code is incomplete.
            ';' => return Vec::new(),
            _ => {}
        }
        current.push(character);
    }
    if !current.trim().is_empty() {
        found.push(current.trim().to_owned());
    }
    found
}

/// The pin expression without the wrapper that interrupts need.
fn bare(expression: &str) -> &str {
    let expression = expression.trim();
    expression
        .strip_prefix("digitalPinToInterrupt(")
        .and_then(|inner| inner.strip_suffix(')'))
        .map_or(expression, str::trim)
}

#[derive(Default)]
struct Names {
    single: HashMap<String, String>,
    lists: HashMap<String, Vec<String>>,
}

impl Names {
    fn read(masked: &[String]) -> Self {
        let mut names = Self::default();
        for text in masked {
            for capture in DEFINE.captures_iter(text) {
                names.single.insert(capture[1].into(), capture[2].into());
            }
            for capture in CONSTANT.captures_iter(text) {
                let name = &capture[4];
                let fixed = (1..=3).any(|group| capture.get(group).is_some());
                // A plain variable counts only when nothing changes it later.
                if fixed || Self::assignments(masked, name) <= 1 {
                    names.single.insert(name.into(), capture[5].into());
                }
            }
            for capture in ARRAY.captures_iter(text) {
                let items = capture[2].split(',').map(|item| item.trim().to_owned());
                let items = items.filter(|item| !item.is_empty()).collect();
                names.lists.insert(capture[1].into(), items);
            }
        }
        names
    }

    fn assignments(masked: &[String], name: &str) -> usize {
        let pattern = regex(&format!(
            r"\b{name}\s*(?:[-+*/%&|^]?=[^=]|\+\+|--)|(?:\+\+|--)\s*{name}\b"
        ));
        masked
            .iter()
            .map(|text| pattern.find_iter(text).count())
            .sum()
    }

    /// The pins an expression stands for, or `None` when it cannot be known.
    fn resolve(&self, board: Option<&Board>, expression: &str, depth: u8) -> Option<Vec<u8>> {
        let expression = bare(expression);
        if let Some((name, _)) = expression.split_once('[') {
            let mut found = Vec::new();
            for item in self.lists.get(name.trim())? {
                found.extend(self.resolve(board, item, depth)?);
            }
            return Some(found);
        }
        if let Ok(number) = expression.parse::<u8>() {
            return Some(vec![number]);
        }
        if depth > 0 {
            if let Some(value) = self.single.get(expression) {
                return self.resolve(board, value, depth - 1);
            }
        }
        board?.number(expression).map(|number| vec![number])
    }
}

/// Find every pin the sketch touches and check it against the board.
pub fn pin_report(files: &[SourceFile], board: Option<&'static Board>) -> PinReport {
    let files: Vec<&SourceFile> = files
        .iter()
        .filter(|file| SourceFile::is_code(&file.path))
        .collect();
    let masked: Vec<String> = files.iter().map(|file| mask(&file.text)).collect();
    let names = Names::read(&masked);
    let mut pins: BTreeMap<u8, PinUse> = BTreeMap::new();
    let mut unresolved = Vec::new();
    let (mut servo, mut tone, mut wifi) = (None, None, false);

    for (file, text) in files.iter().zip(&masked) {
        wifi |= text.contains("WiFi.begin") || text.contains("WiFi.softAP");
        let mut record = |at: usize, call: &str, argument: &str, mode: &str| {
            let site = Site {
                path: file.path.clone(),
                line: text[..at].matches('\n').count() + 1,
                call: call.to_owned(),
                pin: argument.to_owned(),
            };
            let Some(mut numbers) = names.resolve(board, argument, 5) else {
                unresolved.push(site);
                return None;
            };
            if mode == "analog input" && board.is_some_and(Board::is_avr) {
                // analogRead(0) means A0 on these boards.
                for number in &mut numbers {
                    if let Some(analog) = board.and_then(|b| b.number(&format!("A{number}"))) {
                        *number = analog;
                    }
                }
            }
            for number in numbers {
                let entry = pins.entry(number).or_insert_with(|| PinUse {
                    number,
                    label: board.map_or_else(|| number.to_string(), |board| board.label(number)),
                    name: None,
                    modes: Vec::new(),
                    sites: Vec::new(),
                });
                if entry.name.is_none() {
                    let name = bare(argument).split('[').next().unwrap_or_default().trim();
                    if names.single.contains_key(name) || names.lists.contains_key(name) {
                        entry.name = Some(name.to_owned());
                    }
                }
                if !entry.modes.iter().any(|known| known == mode) {
                    entry.modes.push(mode.to_owned());
                }
                entry.sites.push(site.clone());
            }
            Some(site)
        };

        for capture in CALL.captures_iter(text) {
            let (whole, call) = (capture.get(0).expect("a match"), &capture[1]);
            let arguments = arguments(text, whole.end());
            let Some(pin) = arguments.first() else {
                continue;
            };
            let mode = match call {
                "pinMode" => match arguments.get(1).map(String::as_str) {
                    Some("OUTPUT" | "OUTPUT_OPEN_DRAIN") => "output",
                    Some("INPUT_PULLUP" | "INPUT_PULLDOWN") => "input with pull resistor",
                    _ => "input",
                },
                "digitalWrite" | "digitalToggle" | "noTone" => "written",
                "digitalRead" | "pulseIn" | "pulseInLong" => "read",
                "analogRead" => "analog input",
                "analogWrite" | "ledcAttachPin" | "ledcAttach" | "ledcAttachChannel" => "PWM",
                "attachInterrupt" => "interrupt",
                "tone" => "tone",
                "touchRead" => "touch",
                "dacWrite" => "analog output",
                "shiftOut" | "shiftIn" => "shift register",
                _ => "servo",
            };
            // attachInterrupt(0, …) is the older form: 0 is not a pin there.
            if call == "attachInterrupt"
                && !pin.contains("digitalPinToInterrupt")
                && board.is_some_and(Board::is_avr)
            {
                continue;
            }
            let site = record(whole.start(), call, pin, mode);
            match mode {
                "servo" => servo = servo.or(site),
                "tone" => tone = tone.or(site),
                "shift register" => {
                    if let Some(clock) = arguments.get(1) {
                        record(whole.start(), call, clock, mode);
                    }
                }
                _ => {}
            }
        }
        for capture in OBJECT.captures_iter(text) {
            let whole = capture.get(0).expect("a match");
            let arguments = arguments(text, whole.end());
            for index in object_pins(&capture[1], arguments.len()) {
                if let Some(pin) = arguments.get(*index) {
                    record(whole.start(), &capture[2], pin, &capture[1]);
                }
            }
        }
        for capture in FASTLED.captures_iter(text) {
            let at = capture.get(0).expect("a match").start();
            record(at, "FastLED", &capture[1], "LED strip");
        }
        for capture in BUS.captures_iter(text) {
            let whole = capture.get(0).expect("a match");
            let Some(board) = board else { continue };
            let arguments = arguments(text, whole.end());
            let (mode, roles): (&str, &[&str]) = match &capture[1] {
                "Wire" => ("I2C", &["SDA", "SCL"]),
                "SPI" => ("SPI", &["SCK", "MISO", "MOSI"]),
                "Serial1" => ("serial port", &["RX1", "TX1"]),
                "Serial2" => ("serial port", &["RX2", "TX2"]),
                "Serial3" => ("serial port", &["RX3", "TX3"]),
                _ => ("serial port", &["RX", "TX"]),
            };
            let chosen = mode == "I2C" && arguments.len() >= 2;
            for (index, role) in roles.iter().enumerate() {
                if chosen {
                    record(whole.start(), &capture[1], &arguments[index], mode);
                } else if board.number(role).is_some() {
                    record(whole.start(), &capture[1], role, mode);
                }
            }
        }
    }

    let pins: Vec<PinUse> = pins.into_values().collect();
    let mut issues = Vec::new();
    for pin in &pins {
        check(pin, board, &unresolved, wifi, &mut issues);
    }
    if let Some(board) = board.filter(|board| board.chip == Chip::Atmega328) {
        let timers: [(&Option<Site>, &str, [u8; 2]); 2] = [
            (&servo, "The Servo library", [9, 10]),
            (&tone, "tone()", [3, 11]),
        ];
        for (site, what, affected) in timers {
            let Some(site) = site else { continue };
            for pin in pins
                .iter()
                .filter(|pin| affected.contains(&pin.number) && has(pin, "PWM"))
            {
                issues.push(PinIssue {
                    level: Level::Warning,
                    pin: pin.number,
                    message: format!(
                        "{what} takes the timer that pin {} needs for analogWrite. Move the PWM to pin 5 or 6.",
                        board.label(pin.number)
                    ),
                    path: site.path.clone(),
                    line: site.line,
                });
            }
        }
    }
    issues.sort_by(|a, b| (a.level, &a.path, a.line).cmp(&(b.level, &b.path, b.line)));
    PinReport {
        board: board.map(|board| board.name),
        pins,
        issues,
        unresolved,
    }
}

fn has(pin: &PinUse, mode: &str) -> bool {
    pin.modes.iter().any(|known| known == mode)
}

fn check(
    pin: &PinUse,
    board: Option<&Board>,
    unresolved: &[Site],
    wifi: bool,
    issues: &mut Vec<PinIssue>,
) {
    let mut add = |level, site: &Site, message: String| {
        issues.push(PinIssue {
            level,
            pin: pin.number,
            message,
            path: site.path.clone(),
            line: site.line,
        });
    };
    let label = &pin.label;
    let site = |calls: &[&str]| {
        pin.sites
            .iter()
            .find(|site| calls.contains(&site.call.as_str()))
    };
    let Some(first) = pin.sites.first() else {
        return;
    };

    // Two names for one pin usually means two parts wired to it.
    let bus = |site: &Site| {
        ["Serial", "Wire", "SPI"]
            .iter()
            .any(|bus| site.call.starts_with(bus))
    };
    let mut named: Vec<&Site> = Vec::new();
    for site in pin.sites.iter().filter(|site| !bus(site)) {
        let name = bare(&site.pin);
        let is_name = name.starts_with(|first: char| first.is_alphabetic())
            && board.and_then(|board| board.number(name)).is_none();
        if is_name && !named.iter().any(|known| bare(&known.pin) == name) {
            named.push(site);
        }
    }
    if let [one, other, ..] = named[..] {
        let message = format!(
            "Pin {label} is used as both {} and {}.",
            bare(&one.pin),
            bare(&other.pin)
        );
        add(Level::Warning, other, message);
    }
    if let Some(shared) = pin.sites.iter().find(|site| bus(site)) {
        if let Some(other) = pin.sites.iter().find(|site| !bus(site)) {
            let message = format!(
                "Pin {label} also carries {} ({}). Use a different pin, or the two will disturb each other.",
                shared.call, shared.pin
            );
            add(Level::Warning, other, message);
        }
    }

    if let Some(board) = board {
        if !board.exists(pin.number) {
            let message = format!("{} has no pin {}.", board.name, pin.number);
            return add(Level::Error, first, message);
        }
        let can = board.abilities(pin.number);
        if can.flash {
            let message = format!(
                "Pin {label} is wired to the board's flash memory. Using it crashes the board, so choose another."
            );
            return add(Level::Error, first, message);
        }
        if can.input_only {
            let drives = site(&["digitalWrite", "analogWrite", "tone"])
                .or_else(|| site(&["pinMode"]).filter(|_| has(pin, "output")));
            if let Some(site) = drives {
                let message = format!("Pin {label} can only read. It cannot drive an output.");
                return add(Level::Error, site, message);
            }
            if has(pin, "input with pull resistor") {
                let message = format!(
                    "Pin {label} has no internal pull resistor. Add a 10 kΩ resistor on the board."
                );
                add(Level::Warning, first, message);
            }
        }
        if let Some(site) = site(&["analogWrite"]).filter(|_| !can.pwm) {
            let message =
                format!("Pin {label} has no PWM, so analogWrite only switches it fully on or off.");
            add(Level::Warning, site, message);
        }
        if let Some(site) = site(&["analogRead"]) {
            let second_adc = matches!(pin.number, 0 | 2 | 4 | 12..=15 | 25..=27);
            if !can.analog {
                let message = format!("Pin {label} cannot measure a voltage.");
                add(Level::Error, site, message);
            } else if wifi && board.chip == Chip::Esp32 && second_adc {
                let message = format!(
                    "analogRead on {label} stops working while WiFi is on. Use GPIO32 to GPIO39."
                );
                add(Level::Error, site, message);
            }
        }
        if let Some(site) = site(&["attachInterrupt"]).filter(|_| !can.interrupt) {
            let message = format!("Pin {label} cannot trigger an interrupt on this board.");
            add(Level::Error, site, message);
        }
        if can.boot {
            let message = format!(
                "Pin {label} is read while the board starts. A part that pulls it the wrong way stops the board from booting."
            );
            add(Level::Note, first, message);
        }
    }

    if let Some(site) = site(&["digitalWrite"]) {
        // A pinMode() that could not be followed may be the one for this pin.
        let unknown = unresolved.iter().any(|site| site.call == "pinMode");
        let input = has(pin, "input") || has(pin, "input with pull resistor");
        if !has(pin, "output") && !unknown {
            let message = if input {
                format!(
                    "Pin {label} is written but set as an input. Use pinMode({}, OUTPUT).",
                    site.pin
                )
            } else {
                format!(
                    "Pin {label} is written but never set as an output. Add pinMode({}, OUTPUT) to setup().",
                    site.pin
                )
            };
            add(Level::Warning, site, message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(code: &str, id: &str) -> PinReport {
        pin_report(&[SourceFile::new("a.ino", code)], board(id))
    }

    fn says(report: &PinReport, text: &str) -> bool {
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains(text))
    }

    #[test]
    fn every_header_label_resolves_to_a_pin_or_is_power() {
        let power = [
            "IOREF", "RESET", "3V3", "5V", "GND", "VIN", "AREF", "EN", "RSV", "RST", "VBUS",
            "VSYS", "3V3_EN", "RUN",
        ];
        let boards = [
            "uno",
            "nano",
            "megaatmega2560",
            "leonardo",
            "esp32dev",
            "nodemcuv2",
            "pico",
        ];
        for id in boards {
            let board = board(id).unwrap();
            for label in board.left.iter().chain(board.right) {
                assert!(
                    power.contains(label) || board.number(label).is_some(),
                    "{} {label}",
                    board.name
                );
            }
        }
    }

    #[test]
    fn boards_are_recognised_and_lookalikes_are_not() {
        assert_eq!(board("arduino:avr:uno").unwrap().name, "Arduino UNO");
        let nano = board("arduino:avr:nano:cpu=atmega328old").unwrap();
        assert_eq!(nano.name, "Arduino Nano");
        assert!(board("esp32:esp32:esp32").is_some());
        assert!(board("esp8266:esp8266:d1_mini").is_some());
        for other in [
            "arduino:renesas_uno:unor4wifi",
            "esp32:esp32:esp32s3",
            "esp32:esp32:esp32cam",
            "esp32:esp32:pico",
            "arduino:esp32:nano_nora",
            "arduino:megaavr:nona4809",
        ] {
            assert!(board(other).is_none(), "{other}");
        }
        let ini = "[env]\nboard = uno\n[env:b]\nboard = esp32dev ; main\n";
        assert_eq!(platformio_board(ini, "b").as_deref(), Some("esp32dev"));
        assert_eq!(platformio_board(ini, "a").as_deref(), Some("uno"));
    }

    #[test]
    fn pins_follow_constants_arrays_and_helpers() {
        let report = report(
            "#define LED 6\nconst byte BUTTON = 2;\nint sensor = A1;\nint leds[] = {7, 8};\n\
             void setup() {\n pinMode(LED, OUTPUT);\n pinMode(BUTTON, INPUT_PULLUP);\n\
             for (int i = 0; i < 2; i++) pinMode(leds[i], OUTPUT);\n\
             attachInterrupt(digitalPinToInterrupt(BUTTON), hit, FALLING);\n}\n\
             void loop() { analogWrite(LED, analogRead(sensor)); analogRead(0); }",
            "arduino:avr:uno",
        );
        let labels: Vec<_> = report
            .pins
            .iter()
            .map(|pin| (pin.label.as_str(), pin.name.as_deref()))
            .collect();
        assert_eq!(
            labels,
            [
                ("2", Some("BUTTON")),
                ("6", Some("LED")),
                ("7", Some("leds")),
                ("8", Some("leds")),
                ("A0", None),
                ("A1", Some("sensor"))
            ]
        );
        assert!(report.issues.is_empty(), "{:?}", report.issues);
    }

    #[test]
    fn a_changing_variable_is_reported_as_unknown() {
        let report = report(
            "int pin = 4;\nvoid loop() { pin++; digitalWrite(pin, HIGH); }",
            "uno",
        );
        assert!(report.pins.is_empty());
        assert_eq!(report.unresolved[0].line, 2);
    }

    #[test]
    fn avr_mistakes_are_found() {
        let found = report(
            "#define LED 1\n#define BUZZER 4\nServo arm;\nvoid setup() { Serial.begin(9600); pinMode(LED, OUTPUT);\n\
             arm.attach(6); analogWrite(9, 10); analogWrite(BUZZER, 10); digitalWrite(7, HIGH); digitalWrite(40, 1);\n\
             attachInterrupt(digitalPinToInterrupt(5), f, RISING); }",
            "uno",
        );
        for text in [
            "also carries Serial",
            "Servo library takes the timer",
            "4 has no PWM",
            "never set as an output",
            "no pin 40",
            "5 cannot trigger",
        ] {
            assert!(says(&found, text), "{text}: {:#?}", found.issues);
        }
        assert_eq!(found.issues[0].level, Level::Error);
    }

    #[test]
    fn esp32_limits_are_found() {
        let found = report(
            "void setup() { WiFi.begin(a, b); pinMode(34, OUTPUT); pinMode(6, OUTPUT); pinMode(12, OUTPUT); analogRead(25); }",
            "esp32dev",
        );
        for text in [
            "only read",
            "flash memory",
            "while the board starts",
            "WiFi is on",
        ] {
            assert!(says(&found, text), "{text}: {:#?}", found.issues);
        }
    }

    #[test]
    fn two_names_for_one_pin_are_a_conflict() {
        let found = report(
            "#define LED 4\n#define BUTTON 4\nvoid setup() { pinMode(LED, OUTPUT); pinMode(BUTTON, INPUT); }",
            "uno",
        );
        assert!(says(&found, "both LED and BUTTON"));
    }

    #[test]
    fn unknown_boards_still_list_pins() {
        let found = report("void setup() { pinMode(99, OUTPUT); }", "some:other:board");
        assert_eq!(found.pins[0].number, 99);
        assert!(found.board.is_none() && found.issues.is_empty());
    }
}
