//! What a toolchain message means and what to do about it, in plain words.

use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Explanation {
    /// What went wrong.
    pub cause: String,
    /// What to do next.
    pub fix: String,
    /// An Arduino library that provides what is missing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

type Rule = (&'static str, &'static str, &'static str);

/// Pattern, cause, fix. `$1` stands for the first captured group. The first
/// rule that matches wins, so specific ones come first.
const RULES: &[Rule] = &[
    (
        r"[\\/]\?{2,}[^\\/]*[\\/].*(?i:invalid argument|no such file)",
        "A folder in the path has letters this board's compiler cannot open.",
        "Move the project, and any library it uses, to a folder with a plain English name such as C:\\Arduino.",
    ),
    (
        r"(?i)main file missing from sketch: .*?([^\\/]+\.ino)",
        "The main file has to have the same name as its folder.",
        "Rename the main file to $1, or rename the folder to match the file.",
    ),
    (r"(?i)verification error|verification failed|verify error|md5 of file does not match",
     "Flash verification failed.", "Check power and the selected board. Reconnect and verify the intended image before retrying."),
    (r"(?i)wrong boot mode|no serial data received",
     "The bootloader did not respond.", "Check the port, board boot mode and USB data cable. Follow the board's download mode instructions."),
    (r"(?i)platform .*not found|platform not installed",
     "The board platform is unavailable.", "Check the board ID and install its matching core in Boards."),

    (
        r"'(setup|loop)' was not declared|undefined reference to [`'](setup|loop)(?:\(\))?'",
        "Every sketch needs both setup() and loop().",
        "Add the missing function. An empty body is fine.",
    ),
    (
        r"'(\w+)' was not declared in this scope; did you mean '(\w+)'",
        "'$1' is not a known name.",
        "Check the spelling. The compiler suggests '$2'.",
    ),
    (
        r"'(\w+)' was not declared in this scope",
        "'$1' is used before anything with that name exists.",
        "Check the spelling and capital letters, declare it first, or include the library that provides it.",
    ),
    (
        r"'(\w+)' does not name a type",
        "The compiler does not know the type '$1'.",
        "Include the library that defines it. If this is a statement, move it inside a function.",
    ),
    (
        r"expected (?:'([;,)\]}])'|(?:',' or )?'([;])') before",
        "Punctuation is missing just before this point.",
        "Look at the end of the previous line; that is usually where it belongs.",
    ),
    (
        r"expected '\}' at end of input",
        "A block was opened with '{' and never closed.",
        "Count the braces in the last function you edited.",
    ),
    (
        r"expected (?:declaration|unqualified-id) before '\}'",
        "There is one '}' too many.",
        "Remove it, or add the '{' it should match.",
    ),
    (
        r"expected (?:unqualified-id|constructor, destructor)",
        "This code is outside any function, or the line above is incomplete.",
        "Move statements into setup() or loop() and check the line above.",
    ),
    (
        r"redefinition of '([^']+)'|multiple definition of [`']([^`']+)'",
        "The same name is defined twice.",
        "Remove one of them. In a header, add #pragma once and keep function bodies in a .cpp file.",
    ),
    (
        r"undefined reference to [`']([^`']+)'",
        "'$1' is declared but its code was not found.",
        "Write the function, or check that the library which contains it is installed.",
    ),
    (
        r"too (few|many) arguments to function '([^']+)'",
        "The call has too $1 arguments.",
        "Match the parameters of $2.",
    ),
    (
        r"invalid conversion from '([^']+)' to '([^']+)'",
        "A value of type '$1' is used where '$2' is needed.",
        "Change the variable's type or convert the value on purpose.",
    ),
    (
        r"assignment of read-only variable '([^']+)'",
        "'$1' is a constant, so it cannot change.",
        "Remove const if it has to change while the sketch runs.",
    ),
    (
        r"(?:has no|no) member(?: function)? named '([^']+)'",
        "The object has no '$1'.",
        "Check the spelling, or the library version: names change between major versions.",
    ),
    (
        r"unused variable '([^']+)'",
        "'$1' is never used.",
        "Delete it, or use it.",
    ),
    (
        r"comparison (?:of integer expressions of different signedness|between signed and unsigned)",
        "Signed and unsigned numbers are compared, which goes wrong for negative values.",
        "Use the same kind of number on both sides. millis() needs unsigned long.",
    ),
    (
        r"control reaches end of non-void function|no return statement in function returning non-void",
        "The function promises a result but can end without one. On an ESP this crashes.",
        "Add a return statement for every path, or make the function void.",
    ),
    (
        r"(?:region [`'](?:text|iram\w*|FLASH|flash)\S*' overflowed|text section exceeds|Sketch too big)",
        "The program does not fit in the board's flash memory.",
        "Open the Memory tab to see what is largest, then drop unused libraries or choose a bigger board.",
    ),
    (
        r"(?:data section exceeds|region [`'](?:data|dram\w*|RAM|ram)\S*' overflowed|Not enough memory)",
        "The variables do not fit in the board's RAM.",
        "Open the Memory tab to see what is largest. Wrap fixed text in F(\"…\") and shrink buffers.",
    ),
    (
        r"(?i)low memory available",
        "Little RAM is left for the stack, so the sketch may crash at random.",
        "Wrap fixed text in F(\"…\"), shrink buffers, and prefer smaller number types.",
    ),
    (
        r"(?i)(?:access is denied|permission denied|resource busy|could not (?:exclusively )?open port|can't open device)",
        "The serial port is in use or not allowed.",
        "Close any other serial monitor. On Linux, add your user to the dialout group and sign in again.",
    ),
    (
        r"(?i)(?:stk500|not in sync|programmer is not responding)",
        "The board did not answer the uploader.",
        "Check the board and port. An older Nano needs the option :cpu=atmega328old after its board ID.",
    ),
    (
        r"(?i)(?:failed to connect to esp|wrong boot mode|timed out waiting for packet header)",
        "The ESP chip is not in download mode.",
        "Hold BOOT while the upload starts, then release it. Disconnect anything wired to GPIO 0, 2 or 12.",
    ),
    (
        r"(?i)(?:no device found on|cannot find the file specified|no such device|port.*(?:not found|doesn't exist))",
        "The port is gone.",
        "Reconnect the board, try another USB cable, then rescan ports.",
    ),
    (
        r"(?i)platform '?([\w:.\-]+)'? (?:is )?not (?:found|installed)|platform not installed",
        "Support for this board is not installed.",
        "Open Boards and libraries and install the platform.",
    ),
];

/// Headers that a library provides, for installs by name.
const LIBRARIES: &[(&str, &str)] = &[
    ("AccelStepper.h", "AccelStepper"),
    ("Adafruit_GFX.h", "Adafruit GFX Library"),
    ("Adafruit_NeoPixel.h", "Adafruit NeoPixel"),
    ("Adafruit_SSD1306.h", "Adafruit SSD1306"),
    ("Adafruit_Sensor.h", "Adafruit Unified Sensor"),
    ("ArduinoJson.h", "ArduinoJson"),
    ("Bounce2.h", "Bounce2"),
    ("DHT.h", "DHT sensor library"),
    ("DallasTemperature.h", "DallasTemperature"),
    ("FastLED.h", "FastLED"),
    ("IRremote.h", "IRremote"),
    ("IRremote.hpp", "IRremote"),
    ("Keypad.h", "Keypad"),
    ("LiquidCrystal.h", "LiquidCrystal"),
    ("LiquidCrystal_I2C.h", "LiquidCrystal I2C"),
    ("MFRC522.h", "MFRC522"),
    ("OneWire.h", "OneWire"),
    ("PubSubClient.h", "PubSubClient"),
    ("RTClib.h", "RTClib"),
    ("Servo.h", "Servo"),
    ("Stepper.h", "Stepper"),
    ("TFT_eSPI.h", "TFT_eSPI"),
    ("U8g2lib.h", "U8g2"),
    ("WiFiManager.h", "WiFiManager"),
];

static COMPILED: LazyLock<Vec<(Regex, &'static str, &'static str)>> = LazyLock::new(|| {
    RULES
        .iter()
        .map(|(pattern, cause, fix)| (Regex::new(pattern).expect("a fixed pattern"), *cause, *fix))
        .collect()
});
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([\w./+\-]+\.h(?:pp|h)?): No such file or directory").expect("a fixed pattern")
});

/// Include uploader failures that have no GCC file or line number.
pub fn diagnose(log: &str, success: bool) -> Option<Explanation> {
    if success {
        return None;
    }
    let segment = log.rsplit("--- Upload ---").next()?;
    segment.lines().rev().take(100).find_map(explain)
}

/// Explain a diagnostic or a line of tool output. `None` when there is nothing
/// to add to the message itself.
pub fn explain(message: &str) -> Option<Explanation> {
    // Some compilers quote with typographic marks.
    let message = message.replace(['\u{2018}', '\u{2019}'], "'");
    if let Some(capture) = HEADER.captures(&message) {
        return Some(missing_header(&capture[1]));
    }
    let (rule, capture) = COMPILED
        .iter()
        .find_map(|rule| Some((rule, rule.0.captures(&message)?)))?;
    let fill = |template: &str| {
        let mut text = template.to_owned();
        for group in 1..capture.len() {
            let value = capture.get(group).map_or("", |value| value.as_str());
            text = text.replace(&format!("${group}"), value);
        }
        text
    };
    let library = message.contains("does not name a type").then(|| {
        LIBRARIES
            .iter()
            .find(|(header, _)| header.trim_end_matches(".h") == &capture[1])
            .map(|(_, library)| library.to_string())
    });
    Some(Explanation {
        cause: fill(rule.1),
        fix: fill(rule.2),
        library: library.flatten(),
    })
}

fn missing_header(header: &str) -> Explanation {
    let name = header.rsplit('/').next().unwrap_or(header);
    let library = LIBRARIES
        .iter()
        .find(|(candidate, _)| *candidate == name)
        .map(|(_, library)| library.to_string());
    let fix = if name.starts_with("ESP8266") {
        "This file belongs to ESP8266 boards. Choose an ESP8266 board.".into()
    } else if matches!(
        name,
        "WiFi.h" | "esp_wifi.h" | "BluetoothSerial.h" | "WebServer.h"
    ) {
        "This file comes with boards that have a radio. Choose an ESP32, or install the library for your shield.".into()
    } else if let Some(library) = &library {
        format!("Install the library \"{library}\" from Boards and libraries.")
    } else {
        "Search for it in Boards and libraries. For a file of your own, check its name and use quotes: #include \"file.h\".".into()
    };
    Explanation {
        cause: format!("The file {name} was not found, so its library is not installed."),
        fix,
        library,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_mistakes_get_a_cause_and_a_fix() {
        let typo =
            explain("'digitalWrit' was not declared in this scope; did you mean 'digitalWrite'?")
                .unwrap();
        assert!(typo.fix.contains("'digitalWrite'"));
        assert!(explain("expected ';' before '}' token")
            .unwrap()
            .fix
            .contains("previous line"));
        assert!(explain("expected ',' or ';' before 'digitalWrite'").is_some());
        assert!(explain("undefined reference to `loop'")
            .unwrap()
            .cause
            .contains("loop()"));
        assert!(
            explain("avrdude: stk500_recv(): programmer is not responding")
                .unwrap()
                .fix
                .contains("atmega328old")
        );
        assert!(
            explain("A fatal error occurred: Failed to connect to ESP32")
                .unwrap()
                .fix
                .contains("BOOT")
        );
        assert_eq!(explain("Compiling sketch..."), None);
    }

    #[test]
    fn missing_headers_name_their_library() {
        let found = explain("DHT.h: No such file or directory").unwrap();
        assert_eq!(found.library.as_deref(), Some("DHT sensor library"));
        assert_eq!(
            explain("motor.h: No such file or directory")
                .unwrap()
                .library,
            None
        );
        assert_eq!(
            explain("'Servo' does not name a type")
                .unwrap()
                .library
                .as_deref(),
            Some("Servo")
        );
    }

    #[test]
    fn folder_problems_are_explained() {
        let found = explain("avr-g++: C:\\????\\Blink\\a.cpp: Invalid argument").unwrap();
        assert!(found.fix.contains("plain English name"));
        let line = "Error: main file missing from sketch: C:\\Sketches\\Lamp\\Lamp.ino";
        assert!(explain(line).unwrap().fix.contains("Lamp.ino"));
    }

    #[test]
    fn typographic_quotes_are_understood() {
        assert!(explain("\u{2018}x\u{2019} was not declared in this scope").is_some());
    }
}

#[test]
fn uploader_diagnosis_uses_the_failed_stage() {
    let log = "permission denied\n--- Upload ---\nverification error";
    assert_eq!(
        diagnose(log, false).unwrap().cause,
        "Flash verification failed."
    );
    assert!(diagnose(log, true).is_none());
    assert!(diagnose("Platform 'missing:avr' not found", false).is_some());
}
