//! Text from outside, and errors, in a form a person can read.

use std::io;

/// Windows-1252 for the bytes 0x80 to 0x9F, where it differs from Latin-1.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Decode text that should be UTF-8 but may hold older single-byte characters,
/// as compilers and old libraries produce. Every byte becomes something, so a
/// stray character never hides the rest.
pub fn decode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        for &byte in chunk.invalid() {
            text.push(match byte {
                0x80..=0x9f => WINDOWS_1252[usize::from(byte - 0x80)],
                _ => char::from(byte),
            });
        }
    }
    text
}

/// What an operating system error means, without codes.
pub fn plain_io(error: &io::Error) -> String {
    let windows_name = cfg!(windows) && matches!(error.raw_os_error(), Some(123 | 206));
    let known = match error.kind() {
        _ if windows_name => "The name is too long or has characters that Windows does not allow.",
        io::ErrorKind::NotFound => "The file or folder does not exist.",
        io::ErrorKind::PermissionDenied => {
            "Access was denied. It may be read-only or open in another program."
        }
        io::ErrorKind::AlreadyExists => "Something with that name already exists.",
        io::ErrorKind::StorageFull => "The disk is full.",
        io::ErrorKind::InvalidFilename => "The name is too long or not allowed.",
        io::ErrorKind::TimedOut => "It took too long to answer.",
        io::ErrorKind::ConnectionRefused => "Nothing answered at that address.",
        _ => "",
    };
    if !known.is_empty() && error.raw_os_error().is_some() {
        return known.into();
    }
    let text = error.to_string();
    if let Some((before, code)) = text.rsplit_once(" (os error ") {
        if code.ends_with(')') {
            return before.to_owned();
        }
    }
    if text.is_empty() && !known.is_empty() {
        return known.into();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_bytes_are_shown_and_utf8_beside_them_survives() {
        assert_eq!(decode(b"25\xb0C caf\xe9 \x80"), "25°C café €");
        assert_eq!(decode("प्रोजेक्ट/a.h: 25".as_bytes()), "प्रोजेक्ट/a.h: 25");
        let mut mixed = "José/a.h: ".as_bytes().to_vec();
        mixed.push(0xb0);
        assert_eq!(decode(&mixed), "José/a.h: °");
    }

    #[test]
    fn system_errors_carry_no_codes() {
        let missing = std::fs::read("surely/not/here").unwrap_err();
        assert_eq!(plain_io(&missing), "The file or folder does not exist.");
        let other = io::Error::other("The kit is damaged");
        assert_eq!(plain_io(&other), "The kit is damaged");
    }
}
