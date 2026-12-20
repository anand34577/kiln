//! Keystroke to byte-sequence mapping for the terminal.
//!
//! Kept free of any UI dependency so it can be tested directly: the app maps its
//! own key events onto [`Key`] and sends the returned bytes.

/// A key that does not produce text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Enter,
    Tab,
    Backspace,
    Escape,
    Up,
    Down,
    Right,
    Left,
    Home,
    End,
    Delete,
    Insert,
    PageUp,
    PageDown,
}

impl Key {
    /// The bytes this key sends.
    ///
    /// `application_cursor` follows DECCKM: full-screen editors such as `vim` or
    /// `less` switch the cursor keys to the `ESC O` form, and sending the wrong
    /// one moves the cursor nowhere.
    pub fn sequence(self, application_cursor: bool) -> &'static [u8] {
        let (normal, application): (&'static [u8], &'static [u8]) = match self {
            Key::Up => (b"\x1b[A", b"\x1bOA"),
            Key::Down => (b"\x1b[B", b"\x1bOB"),
            Key::Right => (b"\x1b[C", b"\x1bOC"),
            Key::Left => (b"\x1b[D", b"\x1bOD"),
            Key::Home => (b"\x1b[H", b"\x1bOH"),
            Key::End => (b"\x1b[F", b"\x1bOF"),
            Key::Insert => (b"\x1b[2~", b"\x1b[2~"),
            Key::Delete => (b"\x1b[3~", b"\x1b[3~"),
            Key::PageUp => (b"\x1b[5~", b"\x1b[5~"),
            Key::PageDown => (b"\x1b[6~", b"\x1b[6~"),
            Key::Enter => (b"\r", b"\r"),
            Key::Tab => (b"\t", b"\t"),
            Key::Backspace => (b"\x7f", b"\x7f"),
            Key::Escape => (b"\x1b", b"\x1b"),
        };
        if application_cursor
            && matches!(
                self,
                Key::Up | Key::Down | Key::Right | Key::Left | Key::Home | Key::End
            )
        {
            application
        } else {
            normal
        }
    }
}

/// The control byte for `Ctrl` plus a letter, in either case.
pub fn control_byte(character: char) -> Option<u8> {
    let lower = character.to_ascii_lowercase();
    match lower {
        'a'..='z' => Some(lower as u8 - b'a' + 1),
        ' ' | '@' => Some(0),
        '[' => Some(0x1b),
        '\\' => Some(0x1c),
        ']' => Some(0x1d),
        '^' => Some(0x1e),
        '_' => Some(0x1f),
        '?' => Some(0x7f),
        _ => None,
    }
}

/// Convenience wrapper for callers that hold a key name rather than [`Key`].
pub fn key_sequence(key: Key, application_cursor: bool) -> &'static [u8] {
    key.sequence(application_cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_switch_to_the_application_cursor_form() {
        assert_eq!(Key::Up.sequence(false), b"\x1b[A");
        assert_eq!(Key::Up.sequence(true), b"\x1bOA");
        assert_eq!(Key::Left.sequence(true), b"\x1bOD");
    }

    #[test]
    fn editing_keys_are_stable_in_both_modes() {
        assert_eq!(Key::Enter.sequence(true), b"\r");
        assert_eq!(Key::Backspace.sequence(true), b"\x7f");
        assert_eq!(Key::Delete.sequence(false), b"\x1b[3~");
    }

    #[test]
    fn control_bytes_cover_interrupt_and_end_of_file() {
        assert_eq!(control_byte('c'), Some(3));
        assert_eq!(control_byte('C'), Some(3));
        assert_eq!(control_byte('d'), Some(4));
        assert_eq!(control_byte('?'), Some(127));
        assert_eq!(control_byte('1'), None);
    }
}
