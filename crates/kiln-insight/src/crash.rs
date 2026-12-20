//! Turn an ESP crash report into a reason and the lines of code behind it.

use std::{path::Path, sync::LazyLock};

use regex::Regex;
use serde::Serialize;

use crate::memory::readable;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Frame {
    pub address: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Crash {
    /// What the board reported.
    pub reason: String,
    /// What that means, and what to look for.
    pub meaning: String,
    /// Innermost call first. Empty when the report holds no addresses.
    pub frames: Vec<Frame>,
    /// Why the frames have no names, when they do not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved: Option<String>,
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a fixed pattern")
}

static START: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"Guru Meditation Error|(?m:^Exception \(\d+\))|abort\(\) was called|Brownout detector|Stack smashing|Soft WDT reset|stack overflow in task|assert failed:",
    )
});
static PANIC: LazyLock<Regex> = LazyLock::new(|| regex(r"panic'ed \(([^)]+)\)"));
static EXCEPTION: LazyLock<Regex> = LazyLock::new(|| regex(r"^Exception \((\d+)\)"));
static BACKTRACE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"Backtrace:((?:\s*0x[0-9a-fA-F]{8}:0x[0-9a-fA-F]{8})+)"));
static PAIR: LazyLock<Regex> = LazyLock::new(|| regex(r"0x([0-9a-fA-F]{8}):0x[0-9a-fA-F]{8}"));
static REGISTERS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?:MEPC\s*:\s*|RA\s*:\s*|epc1=|\bPC\s*:\s*)0x([0-9a-fA-F]{8})"));
static STACK_WORD: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(40[0-9a-fA-F]{6})\b"));

/// Whether this line is where a crash report begins.
pub fn begins(line: &str) -> bool {
    START.is_match(line)
}

/// Find the last crash in serial output. Addresses become names and lines when
/// `firmware` is the ELF file that was flashed.
pub fn crash(serial: &str, firmware: Option<&Path>) -> Option<Crash> {
    let start = START.find_iter(serial).last()?.start();
    let report = &serial[start..];
    let (reason, meaning) = meaning(report);
    let mut frames: Vec<Frame> = addresses(report)
        .into_iter()
        .map(|address| Frame {
            address,
            function: None,
            path: None,
            line: None,
        })
        .collect();
    let unresolved = match firmware {
        _ if frames.is_empty() => None,
        Some(firmware) => name(&mut frames, firmware).err(),
        None => Some("Build the sketch to turn the addresses into names.".into()),
    };
    if unresolved.is_none() && !report.contains("Backtrace:") {
        // A raw stack dump holds many words that only look like code.
        frames.retain(|frame| frame.function.is_some());
    }
    frames.truncate(32);
    Some(Crash {
        reason,
        meaning: meaning.into(),
        frames,
        unresolved,
    })
}

const BAD_MEMORY: &str =
    "The code used memory it must not touch. Look for a null pointer or an index past the end of an array.";
const TOO_LONG: &str =
    "The code kept the processor busy too long. Add delay(1) or yield() to long loops, and keep interrupts short.";
const NOT_CODE: &str =
    "The processor jumped to something that is not code. Look for a missing return statement, a bad callback, or overwritten memory.";
const ALIGNMENT: &str =
    "A pointer was used with a type of the wrong size. Copy the bytes with memcpy instead.";
const DIVISION: &str = "The code divided a whole number by zero.";
const STACK: &str =
    "The stack is full or damaged. Move large arrays out of functions, check array sizes, and look for a function that calls itself.";
const OTHER: &str = "The processor stopped on an error it cannot recover from.";

fn meaning(report: &str) -> (String, &'static str) {
    if report.starts_with("Brownout") {
        return (
            "Brownout".into(),
            "The supply voltage dropped. Use a better USB cable or supply, and power motors and LED strips separately.",
        );
    }
    if let Some(capture) = PANIC.captures(report) {
        let reason = capture[1].to_owned();
        let meaning = match reason.as_str() {
            "LoadProhibited" | "StoreProhibited" | "Load access fault" | "Store access fault" => {
                BAD_MEMORY
            }
            "InstrFetchProhibited" | "IllegalInstruction" | "Illegal instruction" => NOT_CODE,
            "IntegerDivideByZero" => DIVISION,
            "LoadStoreAlignment" | "LoadStoreError" => ALIGNMENT,
            other if other.contains("wdt") || other.contains("Watchdog") => TOO_LONG,
            other if other.contains("tack canary") => STACK,
            _ => OTHER,
        };
        return (reason, meaning);
    }
    if let Some(capture) = EXCEPTION.captures(report) {
        let meaning = match &capture[1] {
            "0" => NOT_CODE,
            "3" | "9" => ALIGNMENT,
            "6" => DIVISION,
            "28" | "29" => BAD_MEMORY,
            _ => OTHER,
        };
        return (format!("Exception {}", &capture[1]), meaning);
    }
    if report.starts_with("Soft WDT") {
        return ("Soft watchdog reset".into(), TOO_LONG);
    }
    if report.starts_with("stack overflow") || report.starts_with("Stack smashing") {
        return ("Stack overflow".into(), STACK);
    }
    (
        "The sketch stopped itself".into(),
        "A check inside the sketch or a library failed. The calls show where.",
    )
}

fn addresses(report: &str) -> Vec<u64> {
    let hex = |text: &str| u64::from_str_radix(text, 16).unwrap_or(0);
    if let Some(capture) = BACKTRACE.captures(report) {
        return PAIR
            .captures_iter(&capture[1])
            .enumerate()
            // Every address after the first is where a call returns to; step
            // back into the call itself.
            .map(|(index, pair)| hex(&pair[1]).saturating_sub(u64::from(index > 0)))
            .collect();
    }
    let mut found: Vec<u64> = REGISTERS
        .captures_iter(report)
        .map(|capture| hex(&capture[1]))
        .filter(|address| *address != 0)
        .collect();
    if let Some((_, stack)) = report.split_once(">>>stack>>>") {
        let stack = stack.split("<<<stack<<<").next().unwrap_or(stack);
        let words = STACK_WORD.captures_iter(stack);
        found.extend(words.map(|capture| hex(&capture[1])));
    }
    found.dedup();
    found
}

fn name(frames: &mut [Frame], firmware: &Path) -> Result<(), String> {
    let loader = addr2line::Loader::new(firmware)
        .map_err(|error| format!("{} could not be read: {error}", firmware.display()))?;
    for frame in frames {
        if let Ok(Some(location)) = loader.find_location(frame.address) {
            frame.path = location.file.map(|file| file.replace('\\', "/"));
            frame.line = location.line.filter(|line| *line > 0);
        }
        frame.function = loader.find_symbol(frame.address).map(readable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ESP32: &str = "hello\nGuru Meditation Error: Core  1 panic'ed (LoadProhibited). Exception was unhandled.\nCore 1 register dump:\nPC      : 0x400d1523\nBacktrace: 0x400d1520:0x3ffb1f30 0x400d3f05:0x3ffb1f50\nRebooting...";

    #[test]
    fn an_esp32_panic_gives_a_reason_and_addresses() {
        let found = crash(ESP32, None).unwrap();
        assert_eq!(found.reason, "LoadProhibited");
        assert!(found.meaning.contains("null pointer"));
        let addresses: Vec<_> = found.frames.iter().map(|frame| frame.address).collect();
        assert_eq!(addresses, [0x400d_1520, 0x400d_3f04]);
        assert!(found.unresolved.unwrap().contains("Build"));
    }

    #[test]
    fn an_esp8266_dump_uses_registers_and_stack() {
        let found = crash(
            "Exception (28):\nepc1=0x40201234 epc2=0x00000000\n>>>stack>>>\n3ffffdc0:  00000000 40202222 3ffe8 00000001\n<<<stack<<<\n",
            None,
        )
        .unwrap();
        assert_eq!(found.reason, "Exception 28");
        assert_eq!(found.frames.len(), 2);
    }

    #[test]
    fn ordinary_output_is_not_a_crash() {
        assert!(crash("temperature 21.5\nException handling ok\n", None).is_none());
        let brownout = crash("Brownout detector was triggered", None).unwrap();
        assert_eq!(brownout.reason, "Brownout");
    }

    #[test]
    fn addresses_get_names_from_the_firmware() {
        let file = std::env::temp_dir().join(format!("kiln-crash-{}.elf", std::process::id()));
        std::fs::write(&file, crate::memory::tests::firmware()).unwrap();
        let found = crash(
            "abort() was called at PC 0x00000004\nBacktrace: 0x00000004:0x3ffb1f30",
            Some(&file),
        );
        let _ = std::fs::remove_file(&file);
        let found = found.unwrap();
        assert_eq!(found.unresolved, None);
        assert_eq!(found.frames[0].function.as_deref(), Some("Motor::run"));
    }
}
