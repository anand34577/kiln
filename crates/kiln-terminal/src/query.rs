//! Answers to the queries a shell sends at startup.
//!
//! Windows pseudo terminals open by asking the host where the cursor is
//! (`ESC[6n`) and block until they get an answer. A terminal that stays silent
//! shows a blank screen and a dead prompt, so the reply is part of the contract,
//! not a nicety.

/// The cursor position report prefix.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
/// Device status report.
const STATUS_QUERY: &[u8] = b"\x1b[5n";
/// Primary device attributes, sent both as `ESC[c` and `ESC[0c`.
const ATTRIBUTES_QUERY: &[u8] = b"\x1b[c";
const ATTRIBUTES_QUERY_ZERO: &[u8] = b"\x1b[0c";

/// Build the replies for any query in `output`. `cursor` is a zero based
/// (row, column) position from the screen model; terminal reports are one based.
pub fn answer(output: &[u8], cursor: (u16, u16)) -> Vec<u8> {
    let mut reply = Vec::new();
    if contains(output, CURSOR_QUERY) {
        reply.extend_from_slice(format!("\x1b[{};{}R", cursor.0 + 1, cursor.1 + 1).as_bytes());
    }
    if contains(output, STATUS_QUERY) {
        reply.extend_from_slice(b"\x1b[0n");
    }
    if contains(output, ATTRIBUTES_QUERY) || contains(output, ATTRIBUTES_QUERY_ZERO) {
        // VT220 with ANSI colour and a 132 column mode: what most programs probe for.
        reply.extend_from_slice(b"\x1b[?62;22c");
    }
    reply
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_query_is_answered_one_based() {
        assert_eq!(answer(b"\x1b[6n", (0, 0)), b"\x1b[1;1R".to_vec());
        assert_eq!(answer(b"\x1b[6n", (3, 7)), b"\x1b[4;8R".to_vec());
    }

    #[test]
    fn output_without_queries_is_left_alone() {
        assert!(answer(b"total 3\r\n", (0, 0)).is_empty());
    }

    #[test]
    fn device_attributes_are_reported_once() {
        assert_eq!(answer(b"\x1b[c", (0, 0)), b"\x1b[?62;22c".to_vec());
        assert_eq!(answer(b"\x1b[0c", (0, 0)), b"\x1b[?62;22c".to_vec());
    }

    #[test]
    fn a_focus_report_sequence_is_not_mistaken_for_a_query() {
        assert!(answer(b"\x1b[?1004h", (0, 0)).is_empty());
    }
}
