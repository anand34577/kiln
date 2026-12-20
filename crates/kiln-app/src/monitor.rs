//! What the board sent: kept as lines with their arrival time and, for the hex
//! view, as raw bytes.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const MAX_LINES: usize = 10_000;
/// A board that never ends its lines still has to show up in pieces.
const MAX_LINE: usize = 4_096;
const MAX_RAW: usize = 64 * 1024;

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct LogLine {
    /// Time since the first byte.
    pub at: Duration,
    pub text: String,
}

#[derive(Default)]
pub(crate) struct Monitor {
    lines: VecDeque<LogLine>,
    partial: String,
    partial_at: Duration,
    raw: VecDeque<u8>,
    /// The bytes of a character split across two reads.
    pending: Vec<u8>,
    started: Option<Instant>,
    pub filter: String,
    pub timestamps: bool,
    pub hex: bool,
}

impl Monitor {
    /// Add bytes as they arrive. Returns the lines they complete.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<String> {
        let at = self.started.get_or_insert_with(Instant::now).elapsed();
        self.raw.extend(bytes);
        self.raw.drain(..self.raw.len().saturating_sub(MAX_RAW));
        let text = decode_stream(&mut self.pending, bytes);
        let mut complete = Vec::new();
        for part in text.split_inclusive('\n') {
            if self.partial.is_empty() {
                self.partial_at = at;
            }
            self.partial.push_str(part);
            if part.ends_with('\n') || self.partial.len() >= MAX_LINE {
                let line = std::mem::take(&mut self.partial);
                let text = without_colours(line.trim_end_matches(['\r', '\n']));
                complete.push(text.clone());
                self.lines.push_back(LogLine {
                    at: self.partial_at,
                    text,
                });
            }
        }
        let extra = self.lines.len().saturating_sub(MAX_LINES);
        self.lines.drain(..extra);
        complete
    }

    /// Forget the data but keep how the user wants to see it.
    pub fn clear(&mut self) {
        *self = Self {
            filter: std::mem::take(&mut self.filter),
            timestamps: self.timestamps,
            hex: self.hex,
            ..Default::default()
        };
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.partial.is_empty()
    }

    /// Every line, the unfinished one last, that contains the filter.
    pub fn shown(&self) -> Vec<(Duration, &str)> {
        let filter = self.filter.trim().to_lowercase();
        let partial = (!self.partial.is_empty()).then_some((self.partial_at, &*self.partial));
        self.lines
            .iter()
            .map(|line| (line.at, line.text.as_str()))
            .chain(partial)
            .filter(|(_, text)| filter.is_empty() || text.to_lowercase().contains(&filter))
            .collect()
    }

    /// The log as it would be copied or saved, with times when they are shown.
    pub fn export(&self) -> String {
        let mut out = String::new();
        for (at, text) in self.shown() {
            if self.timestamps {
                out.push_str(&clock(at));
                out.push_str("  ");
            }
            out.push_str(text);
            out.push('\n');
        }
        out
    }

    /// Everything received, unfiltered, for tools that read it.
    pub fn text(&self) -> String {
        let mut out = String::new();
        for line in &self.lines {
            out.push_str(&line.text);
            out.push('\n');
        }
        out.push_str(&self.partial);
        out
    }

    pub fn hex_rows(&self) -> usize {
        self.raw.len().div_ceil(16)
    }

    /// Sixteen bytes as hex and as the characters they stand for.
    pub fn hex_row(&self, row: usize) -> String {
        let bytes = self.raw.iter().skip(row * 16).take(16);
        let mut hex = String::new();
        let mut text = String::new();
        for (index, byte) in bytes.enumerate() {
            if index == 8 {
                hex.push(' ');
            }
            hex.push_str(&format!("{byte:02X} "));
            text.push(if (0x20..0x7F).contains(byte) {
                char::from(*byte)
            } else {
                '.'
            });
        }
        format!("{:06X}  {hex:<49}  {text}", row * 16)
    }
}

/// Minutes, seconds and milliseconds since the first byte.
pub(crate) fn clock(at: Duration) -> String {
    let seconds = at.as_secs();
    let millis = at.subsec_millis();
    format!("{:02}:{:02}.{millis:03}", seconds / 60, seconds % 60)
}

/// ESP-IDF logs carry terminal colour codes that mean nothing here.
fn without_colours(line: &str) -> String {
    if !line.contains('\u{1b}') {
        return line.to_owned();
    }
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("\u{1b}[") {
        out.push_str(&rest[..at]);
        let code = &rest[at + 2..];
        let end = code.find(|c: char| c.is_ascii_alphabetic());
        rest = end.map_or("", |end| &code[end + 1..]);
    }
    out.push_str(rest);
    out
}

/// Decode a chunk of a byte stream, keeping back a character that continues in
/// the next chunk.
fn decode_stream(pending: &mut Vec<u8>, bytes: &[u8]) -> String {
    pending.extend_from_slice(bytes);
    let mut keep = 0;
    for back in 1..=pending.len().min(3) {
        let byte = pending[pending.len() - back];
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let length = match byte {
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => 1,
        };
        if length > back {
            keep = back;
        }
        break;
    }
    let tail = pending.split_off(pending.len() - keep);
    let text = String::from_utf8_lossy(pending).into_owned();
    *pending = tail;
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_split_across_serial_reads_survive() {
        let mut pending = Vec::new();
        let mut text = String::new();
        for byte in "21 °C 🦀".as_bytes() {
            text.push_str(&decode_stream(&mut pending, &[*byte]));
        }
        assert_eq!(text, "21 °C 🦀");
        // Garbage from a wrong baud rate is shown, not held back for ever.
        assert_eq!(decode_stream(&mut pending, &[0xFF, 0x41]), "\u{FFFD}A");
        assert!(pending.is_empty());
    }

    #[test]
    fn lines_complete_across_reads_and_lose_colour_codes() {
        let mut monitor = Monitor::default();
        assert!(monitor.push(b"temp").is_empty());
        assert_eq!(
            monitor.push(b":21\r\n\x1b[0;32mI (3) ok\x1b[0m\nhal").len(),
            2
        );
        assert_eq!(monitor.text(), "temp:21\nI (3) ok\nhal");
        monitor.filter = "TEMP".into();
        assert_eq!(monitor.export(), "temp:21\n");
        monitor.timestamps = true;
        assert!(monitor.export().starts_with("00:00.0"));
        monitor.clear();
        assert!(monitor.is_empty() && monitor.timestamps);
    }

    #[test]
    fn hex_rows_align_whatever_their_length() {
        let mut monitor = Monitor::default();
        monitor.push(b"0123456789abcdef\x00Z");
        assert_eq!(monitor.hex_rows(), 2);
        let (full, short) = (monitor.hex_row(0), monitor.hex_row(1));
        assert!(full.starts_with("000000  30 31 ") && full.ends_with("0123456789abcdef"));
        assert_eq!(full.find("0123456789a"), short.find(".Z"));
    }

    #[test]
    fn a_board_that_never_stops_stays_within_bounds() {
        let mut monitor = Monitor::default();
        monitor.push(&vec![b'x'; 3 * MAX_RAW]);
        assert!(monitor.partial.len() <= 3 * MAX_RAW && monitor.raw.len() == MAX_RAW);
        for _ in 0..3 {
            monitor.push("y\n".repeat(MAX_LINES).as_bytes());
        }
        assert_eq!(monitor.lines.len(), MAX_LINES);
    }
}
