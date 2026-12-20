//! Word and API completion for the editor.
//!
//! It completes identifiers already
//! in the buffer, the Arduino core API by name, and a handful of control-flow
//! snippets. It needs no toolchain, works on an unbuilt sketch, and never blocks
//! the frame.

use std::borrow::Cow;

/// Where a suggestion comes from. Shown in the popup so a guess is never
/// mistaken for the compiler's opinion.
#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Word,
    Function,
    Constant,
    Object,
    Snippet,
}

impl Kind {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Word => "in file",
            Self::Function => "function",
            Self::Constant => "constant",
            Self::Object => "library",
            Self::Snippet => "snippet",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Candidate {
    /// What the list shows, with the argument names of a call.
    pub text: String,
    /// What accepting inserts; `$0` marks where the caret goes.
    pub insert: String,
    pub detail: Cow<'static, str>,
    pub kind: Kind,
}

/// The identifier being typed and the object it is a member of, if any.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Word {
    /// Character position where the identifier starts.
    pub start: usize,
    pub prefix: String,
    pub receiver: Option<String>,
    /// After `->` or `::`, which only a language server can complete.
    pub member: bool,
}

impl Word {
    /// Whether the word is worth offering completions for: identifiers cannot
    /// start with a digit, and a single letter would match almost everything.
    /// After `Serial.` the list is short enough to show at once.
    /// With a language server every member access is.
    pub(crate) fn completable(&self, server: bool) -> bool {
        if server && (self.member || self.receiver.is_some()) {
            return true;
        }
        match &self.receiver {
            Some(receiver) => is_object(receiver),
            None => completable(&self.prefix),
        }
    }

    /// True for a word that already stands on its own, such as `INPUT`.
    pub(crate) fn is_complete(&self) -> bool {
        self.receiver.is_none()
            && (KEYWORDS.contains(&self.prefix.as_str())
                || ARDUINO_API
                    .iter()
                    .any(|(name, _)| bare(name) == self.prefix))
    }
}

/// The name of an API entry without its argument list.
pub(crate) fn bare(entry: &str) -> &str {
    entry.split('(').next().unwrap_or(entry)
}

/// `Serial1` and friends share the members of `Serial`.
fn object_name(receiver: &str) -> &str {
    receiver.trim_end_matches(|character: char| character.is_ascii_digit())
}

fn is_object(receiver: &str) -> bool {
    OBJECTS
        .iter()
        .any(|(name, _)| *name == object_name(receiver))
}

fn completable(prefix: &str) -> bool {
    prefix.chars().count() >= 2
        && prefix
            .chars()
            .next()
            .is_some_and(|character| character.is_alphabetic() || character == '_')
}

/// The word that ends at `caret`, a character position.
pub(crate) fn word_at(text: &str, caret: usize) -> Word {
    let end = crate::editor::byte_at(text, caret);
    let identifier = |text: &str| -> usize {
        text.char_indices()
            .rev()
            .take_while(|(_, character)| character.is_alphanumeric() || *character == '_')
            .last()
            .map_or(text.len(), |(byte, _)| byte)
    };
    let start = identifier(&text[..end]);
    let prefix = text[start..end].to_owned();
    let receiver = text[..start].strip_suffix('.').and_then(|before| {
        let receiver = &before[identifier(before)..];
        (!receiver.is_empty()).then(|| receiver.to_owned())
    });
    Word {
        member: text[..start].ends_with("->") || text[..start].ends_with("::"),
        start: text[..start].chars().count(),
        prefix,
        receiver,
    }
}

/// Insert a candidate over the word it completes. Returns the new text and the
/// caret position.
pub(crate) fn accept(
    text: &str,
    word: &Word,
    caret: usize,
    candidate: &Candidate,
) -> (String, usize) {
    let start = crate::editor::byte_at(text, word.start);
    let end = crate::editor::byte_at(text, caret);
    let line = &text[text[..start].rfind('\n').map_or(0, |at| at + 1)..start];
    let mut insert = candidate.insert.as_str();
    if text[end..].starts_with('(') && candidate.kind == Kind::Function {
        // The call already has its parentheses.
        insert = bare(insert);
    }
    if line.trim_end().ends_with("void") {
        insert = insert.strip_prefix("void ").unwrap_or(insert);
    }
    let indent: String = line
        .chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .collect();
    let insert = insert.replace('\n', &format!("\n{indent}"));
    let offset = insert
        .split("$0")
        .next()
        .unwrap_or_default()
        .chars()
        .count();
    (
        format!(
            "{}{}{}",
            &text[..start],
            insert.replace("$0", ""),
            &text[end..]
        ),
        word.start + offset,
    )
}

pub(crate) fn suggestions(text: &str, word: &Word) -> Vec<Candidate> {
    if !word.completable(false) {
        return Vec::new();
    }
    match &word.receiver {
        Some(receiver) => members(receiver, &word.prefix),
        None => candidates(text, &word.prefix),
    }
}

/// The members of a known object such as `Serial`.
fn members(receiver: &str, prefix: &str) -> Vec<Candidate> {
    let object = object_name(receiver);
    let needle = prefix.to_ascii_lowercase();
    ARDUINO_API
        .iter()
        .filter_map(|(entry, detail)| {
            let member = entry.strip_prefix(object)?.strip_prefix('.')?;
            let wanted = member.to_ascii_lowercase().starts_with(&needle);
            (wanted && bare(member) != prefix).then(|| api_candidate(member, detail))
        })
        .collect()
}

fn api_candidate(entry: &str, detail: &'static str) -> Candidate {
    let (insert, kind) = match entry.split_once('(') {
        Some((name, ")")) => (format!("{name}()$0"), Kind::Function),
        Some((name, _)) => (format!("{name}($0)"), Kind::Function),
        None => (format!("{entry}$0"), Kind::Constant),
    };
    Candidate {
        text: entry.to_owned(),
        insert,
        detail: detail.into(),
        kind,
    }
}

/// Every top-level completion matching `prefix`, best first and deduplicated.
pub(crate) fn candidates(text: &str, prefix: &str) -> Vec<Candidate> {
    let mut found: Vec<Candidate> = Vec::new();
    let needle = prefix.to_ascii_lowercase();
    let wanted = |name: &str| name.to_ascii_lowercase().starts_with(&needle) && name != prefix;

    for (name, body) in SNIPPETS {
        // A finished keyword such as `for` still offers its skeleton.
        if name.starts_with(prefix) {
            found.push(Candidate {
                text: (*name).to_owned(),
                insert: (*body).to_owned(),
                detail: match *name {
                    "setup" => "Runs once when the board starts",
                    "loop" => "Runs over and over after setup",
                    _ => "Insert the whole statement",
                }
                .into(),
                kind: Kind::Snippet,
            });
        }
    }
    for (name, detail) in OBJECTS {
        if wanted(name) {
            found.push(Candidate {
                text: (*name).to_owned(),
                insert: format!("{name}$0"),
                detail: (*detail).into(),
                kind: Kind::Object,
            });
        }
    }
    for (name, detail) in ARDUINO_API {
        if wanted(name) && !name.contains('.') {
            found.push(api_candidate(name, detail));
        }
    }
    let mut locals = buffer_words(text);
    locals.sort();
    locals.dedup();
    for name in locals {
        // A signature says more than the same name found in the file.
        let known = found.iter().any(|candidate| bare(&candidate.text) == name);
        if !known && wanted(&name) {
            found.push(Candidate {
                insert: format!("{name}$0"),
                text: name,
                detail: "Used in this file".into(),
                kind: Kind::Word,
            });
        }
    }

    // Names that match by case rank above case-insensitive matches.
    found.sort_by_key(|candidate| {
        (
            !candidate.text.starts_with(prefix),
            candidate.text.len(),
            candidate.text.clone(),
        )
    });
    found.truncate(24);
    found
}

/// Identifier-like words already present in the buffer, ignoring short or
/// obviously boring ones.
fn buffer_words(text: &str) -> Vec<String> {
    text.split(|character: char| !(character.is_alphanumeric() || character == '_'))
        .filter(|word| {
            word.chars().count() >= 3
                && !word.starts_with(char::is_numeric)
                && !KEYWORDS.contains(word)
        })
        .map(str::to_owned)
        .collect()
}

const KEYWORDS: &[&str] = &[
    "void",
    "const",
    "static",
    "return",
    "while",
    "if",
    "else",
    "for",
    "break",
    "continue",
    "switch",
    "case",
    "default",
    "struct",
    "class",
    "auto",
    "unsigned",
    "signed",
    "include",
    "define",
    "using",
    "namespace",
    "true",
    "false",
    "nullptr",
    "sizeof",
];

/// The Arduino core surface most sketches reach for, with the shape a user
/// needs to type the call correctly.
const ARDUINO_API: &[(&str, &str)] = &[
    ("pinMode(pin, mode)", "Configure a pin"),
    ("digitalWrite(pin, value)", "Drive a pin high or low"),
    ("digitalRead(pin)", "Read a digital pin"),
    ("analogRead(pin)", "Read an analog input"),
    ("analogWrite(pin, value)", "PWM or DAC output"),
    ("analogReadResolution(bits)", "Set ADC width"),
    ("analogWriteResolution(bits)", "Set PWM width"),
    ("delay(ms)", "Block for milliseconds"),
    ("delayMicroseconds(us)", "Block for microseconds"),
    ("millis()", "Milliseconds since boot"),
    ("micros()", "Microseconds since boot"),
    (
        "map(value, fromLow, fromHigh, toLow, toHigh)",
        "Rescale a number",
    ),
    ("constrain(value, low, high)", "Clamp a number"),
    ("min(a, b)", "Smaller of two"),
    ("max(a, b)", "Larger of two"),
    ("abs(x)", "Absolute value"),
    ("sq(x)", "Square"),
    ("sqrt(x)", "Square root"),
    ("pow(base, exponent)", "Power"),
    ("random(max)", "Pseudo random"),
    ("randomSeed(seed)", "Seed the generator"),
    ("tone(pin, frequency)", "Square wave on a pin"),
    ("noTone(pin)", "Stop the square wave"),
    ("pulseIn(pin, value)", "Measure a pulse"),
    (
        "shiftOut(dataPin, clockPin, order, value)",
        "Bit bang a byte",
    ),
    ("shiftIn(dataPin, clockPin, order)", "Bit bang a byte in"),
    (
        "attachInterrupt(interrupt, isr, mode)",
        "Run a handler on a pin change",
    ),
    ("detachInterrupt(interrupt)", "Remove a handler"),
    ("interrupts()", "Enable interrupts"),
    ("noInterrupts()", "Disable interrupts"),
    ("Serial.begin(baud)", "Open the serial port"),
    ("Serial.print(value)", "Write a value"),
    ("Serial.println(value)", "Write a value and a newline"),
    ("Serial.write(bytes)", "Write raw bytes"),
    ("Serial.available()", "Bytes waiting"),
    ("Serial.read()", "Read one byte"),
    ("Serial.flush()", "Wait for the transmit buffer"),
    ("Serial.end()", "Close the serial port"),
    ("Wire.begin()", "Join the I2C bus"),
    ("Wire.beginTransmission(address)", "Start an I2C write"),
    ("Wire.endTransmission()", "Finish an I2C write"),
    (
        "Wire.requestFrom(address, count)",
        "Read from an I2C device",
    ),
    ("SPI.begin()", "Join the SPI bus"),
    ("SPI.transfer(value)", "Exchange a byte"),
    ("String", "Text type"),
    ("INPUT", "Pin mode"),
    ("OUTPUT", "Pin mode"),
    ("INPUT_PULLUP", "Pin mode with the internal pull-up"),
    ("HIGH", "Logic level"),
    ("LOW", "Logic level"),
    ("LED_BUILTIN", "The board's own LED"),
    ("A0", "Analog pin name"),
    ("A1", "Analog pin name"),
    ("A2", "Analog pin name"),
    ("A3", "Analog pin name"),
    ("PI", "3.14159"),
    ("DEG_TO_RAD", "Degrees to radians"),
    ("RAD_TO_DEG", "Radians to degrees"),
    ("byte", "8 bit unsigned type"),
    ("uint8_t", "8 bit unsigned type"),
    ("uint16_t", "16 bit unsigned type"),
    ("uint32_t", "32 bit unsigned type"),
    ("int16_t", "16 bit signed type"),
    ("int32_t", "32 bit signed type"),
    ("size_t", "Index and length type"),
    ("boolean", "Bool alias"),
];

/// Objects whose members are listed in `ARDUINO_API` as `Object.member`.
const OBJECTS: &[(&str, &str)] = &[
    ("Serial", "Serial port"),
    ("Wire", "I2C bus"),
    ("SPI", "SPI bus"),
];

const SNIPPETS: &[(&str, &str)] = &[
    ("setup", "void setup() {\n  $0\n}"),
    ("loop", "void loop() {\n  $0\n}"),
    ("for", "for (int i = 0; i < $0; i++) {\n}"),
    ("if", "if ($0) {\n}"),
    ("while", "while ($0) {\n}"),
    ("switch", "switch ($0) {\n  case 0:\n    break;\n}"),
];

/// Popup state, owned by the app so it survives between frames.
#[derive(Default)]
pub(crate) struct Popup {
    open: bool,
    index: usize,
    navigated: bool,
    /// Prefix length last frame, used to tell typing apart from moving the caret.
    previous: usize,
    /// Set after accepting or dismissing so the same word does not reopen the list.
    handoff: bool,
}

impl Popup {
    pub(crate) fn close(&mut self) {
        *self = Self {
            handoff: true,
            ..Self::default()
        };
    }

    /// Open on typing, close when the caret leaves a word.
    pub(crate) fn observe(&mut self, word: &Word, typed: bool, server: bool) {
        let length = word.prefix.chars().count();
        let grew =
            length > self.previous || (length == 0 && (word.receiver.is_some() || word.member));
        self.previous = length;
        if std::mem::take(&mut self.handoff) {
            return;
        }
        if !word.completable(server) {
            self.open = false;
        } else if typed && grew {
            self.open = true;
        }
        if typed || !self.open {
            self.index = 0;
            self.navigated = false;
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn index(&self) -> usize {
        self.index
    }

    /// Whether the arrow keys picked the current row.
    pub(crate) fn navigated(&self) -> bool {
        self.navigated
    }

    pub(crate) fn select(&mut self, index: usize) {
        self.index = index;
        self.navigated = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(text: &str, choice: &str) -> (String, usize) {
        let caret = text.chars().count();
        let word = word_at(text, caret);
        let found = suggestions(text, &word);
        let candidate = found
            .iter()
            .find(|candidate| candidate.text == choice)
            .unwrap_or_else(|| panic!("{choice} not offered in {found:?}"));
        accept(text, &word, caret, candidate)
    }

    #[test]
    fn the_word_is_the_identifier_before_the_caret() {
        let word = word_at("x = (a + bc", 11);
        assert_eq!((word.start, word.prefix.as_str()), (9, "bc"));
        assert_eq!(word.receiver, None);
        let word = word_at("é Serial.prin", 13);
        assert_eq!((word.start, word.prefix.as_str()), (9, "prin"));
        assert_eq!(word.receiver.as_deref(), Some("Serial"));
    }

    #[test]
    fn calls_are_inserted_ready_for_their_arguments() {
        assert_eq!(
            complete("  digitalWr", "digitalWrite(pin, value)"),
            ("  digitalWrite()".into(), 15)
        );
        assert_eq!(complete("mill", "millis()"), ("millis()".into(), 8));
        // Existing parentheses are kept.
        let text = "digi(13)";
        let word = word_at(text, 4);
        let found = suggestions(text, &word);
        let read = found.iter().find(|c| c.text == "digitalRead(pin)").unwrap();
        assert_eq!(accept(text, &word, 4, read).0, "digitalRead(13)");
    }

    #[test]
    fn members_follow_their_object() {
        assert_eq!(
            complete("Serial.pri", "println(value)"),
            ("Serial.println()".into(), 15)
        );
        assert!(!suggestions("Serial1.", &word_at("Serial1.", 8)).is_empty());
        assert!(suggestions("motor.", &word_at("motor.", 6)).is_empty());
    }

    #[test]
    fn snippets_expand_at_the_current_indentation() {
        assert_eq!(
            complete("set", "setup"),
            ("void setup() {\n  \n}".into(), 17)
        );
        assert_eq!(complete("void set", "setup").0, "void setup() {\n  \n}");
        assert_eq!(complete("  whi", "while").0, "  while () {\n  }");
    }

    #[test]
    fn a_finished_word_does_not_swallow_enter() {
        assert!(word_at("INPUT", 5).is_complete());
        assert!(word_at("else", 4).is_complete());
        assert!(!word_at("INPU", 4).is_complete());
    }

    #[test]
    fn the_arduino_api_is_suggested_by_prefix() {
        let found = candidates("void setup() {}", "digi");
        let names: Vec<&str> = found.iter().map(|c| c.text.as_str()).collect();
        assert!(names.contains(&"digitalWrite(pin, value)"));
        assert!(names.contains(&"digitalRead(pin)"));
        assert_eq!(found[0].kind, Kind::Function);
    }

    #[test]
    fn buffer_identifiers_are_offered_and_deduplicated() {
        let text = "int counter = 0;\nvoid loop() { counter++; }";
        let found = candidates(text, "count");
        let matches: Vec<&Candidate> = found
            .iter()
            .filter(|candidate| candidate.text == "counter")
            .collect();
        assert_eq!(matches.len(), 1, "duplicates must collapse");
        assert_eq!(matches[0].kind, Kind::Word);
    }

    #[test]
    fn a_number_is_not_a_completable_prefix() {
        assert!(!completable("11digi"));
        assert!(!completable("d"));
        assert!(completable("digi"));
        assert!(completable("_pin"));
    }

    #[test]
    fn keywords_and_short_words_are_not_suggested() {
        let text = "void if for x ab abc";
        let found = candidates(text, "a");
        assert!(found.iter().all(|candidate| candidate.text != "if"));
        assert!(found.iter().all(|candidate| candidate.text != "ab"));
    }

    #[test]
    fn exact_matches_are_not_offered_back() {
        let found = candidates("digitalWrite", "digitalWrite");
        assert!(found
            .iter()
            .all(|candidate| candidate.text != "digitalWrite"));
    }

    #[test]
    fn an_api_signature_hides_a_bare_buffer_copy() {
        let found = candidates("digitalWrite digitalWrite(1, HIGH);", "digi");
        assert!(found.iter().any(|c| c.text == "digitalWrite(pin, value)"));
        assert!(found.iter().all(|c| c.text != "digitalWrite"));
    }

    #[test]
    fn an_exact_cased_match_ranks_first() {
        let text = "DigitalWrite digitalWrite";
        let found = candidates(text, "digitalWrite");
        assert_eq!(
            found.first().map(|c| c.text.as_str()),
            Some("digitalWrite(pin, value)")
        );
    }
}
