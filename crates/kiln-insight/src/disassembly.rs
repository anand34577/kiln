//! Turning a disassembly into "this source line starts at this address".
//!
//! `avr-objdump -d -l` interleaves source file and line markers with the
//! instructions they belong to. That is enough to place a breakpoint on a line
//! of the sketch without a debugger, a probe or a DWARF parser of our own.

use std::collections::BTreeMap;

/// Where a line of source begins, by project file and 1-based line.
pub type LineMap = BTreeMap<(String, u32), u64>;

/// A marker in the disassembly: `Blink.ino:12` or `/path/Blink.ino:12`.
/// objdump puts them at the start of the line; instructions are indented.
fn marker(line: &str) -> Option<(String, u32)> {
    if line.starts_with([' ', '\t']) {
        return None;
    }
    let text = line.trim_end();
    let (path, number) = text.rsplit_once(':')?;
    if path.is_empty() || number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if name.is_empty() {
        return None;
    }
    Some((name.to_owned(), number.parse().ok()?))
}

/// The address an instruction line begins with: `  1a4:\t0c 94 ...`.
fn instruction(line: &str) -> Option<u64> {
    let text = line.trim_start();
    let (address, rest) = text.split_once(':')?;
    if address.is_empty()
        || !address.chars().all(|c| c.is_ascii_hexdigit())
        || !rest.starts_with(' ') && !rest.starts_with('\t')
    {
        return None;
    }
    u64::from_str_radix(address, 16).ok()
}

/// The first address that belongs to each source line.
///
/// A line that gcc expands into several places keeps its earliest address,
/// which is where a breakpoint should go.
pub fn from_objdump(text: &str) -> LineMap {
    let mut map = LineMap::new();
    let mut current: Option<(String, u32)> = None;
    for line in text.lines() {
        if let Some(found) = marker(line) {
            current = Some(found);
            continue;
        }
        if let (Some(place), Some(address)) = (&current, instruction(line)) {
            map.entry(place.clone()).or_insert(address);
            // One instruction per line; the marker holds until it changes.
        }
    }
    map
}

/// The address to stop at for a file and line, or the closest line above it.
/// Breakpoints follow edits, so a line that disappeared still resolves to the
/// code that surrounded it.
pub fn address(map: &LineMap, file: &str, line: u32) -> Option<u64> {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let mut best: Option<(u32, u64)> = None;
    for ((path, at), address) in map {
        if path != name {
            continue;
        }
        // Exact line first, then the closest line above, then below.
        if *at == line {
            return Some(*address);
        }
        let closer = match best {
            None => true,
            Some((known, _)) => {
                let distance = |value: u32| value.abs_diff(line);
                distance(*at) < distance(known)
            }
        };
        if closer {
            best = Some((*at, *address));
        }
    }
    best.map(|(_, address)| address)
}

/// The source line an address belongs to, or the nearest one above it.
///
/// `file` picks among the files a firmware was built from; without it the
/// nearest line of any file wins.
pub fn line_at(map: &LineMap, address: u64, file: Option<&str>) -> Option<(String, u32)> {
    let name = file.map(|file| file.rsplit(['/', '\\']).next().unwrap_or(file));
    let mut best: Option<(&String, u32, u64)> = None;
    for ((path, line), at) in map {
        if name.is_some_and(|name| path != name) || *at > address {
            continue;
        }
        if best.is_none_or(|(_, _, known)| *at > known) {
            best = Some((path, *line, *at));
        }
    }
    best.map(|(path, line, _)| (path.clone(), line))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recorded from `avr-objdump -d -l` on a compiled Uno sketch.
    const DUMP: &str = "\
Blink.ino.elf:     file format elf32-avr

Disassembly of section .text:

00000000 <__vectors>:
   0:\t0c 94 34 00 \tjmp\t0x68\t; 0x68 <__ctors_end>
   4:\t0c 94 51 00 \tjmp\t0xa2\t; 0xa2 <__bad_interrupt>

000000a2 <main>:
  a2:\t0c 94 69 00 \tjmp\t0xd2\t; 0xd2 <setup>

000000d2 <setup>:
  d2:\t0c 94 00 00 \tjmp\t0x0\t; 0x0 <__vectors>

/tmp/build/Blink.ino:4
 100:\t8f ef       \tldi\tr24, 0xFF\t; 255
 102:\t80 93 04 00 \tsts\t0x0004, r24

/tmp/build/Blink.ino:5
 106:\t80 91 04 00 \tlds\tr24, 0x0004

/tmp/build/Blink.ino:4
 10a:\t10 92 04 00 \tsts\t0x0004, r1
";

    #[test]
    fn each_line_keeps_its_first_address() {
        let map = from_objdump(DUMP);
        assert_eq!(address(&map, "Blink.ino", 4), Some(0x100));
        assert_eq!(address(&map, "Blink.ino", 5), Some(0x106));
        assert_eq!(address(&map, "/tmp/build/Blink.ino", 5), Some(0x106));
    }

    #[test]
    fn a_line_number_alone_is_not_a_marker() {
        assert_eq!(marker(" 102:\t80 93 04 00 \tsts\t0x0004, r24"), None);
        assert_eq!(marker("Blink.ino:4"), Some(("Blink.ino".into(), 4)));
        assert_eq!(
            marker("C:\\build\\Blink.ino:12"),
            Some(("Blink.ino".into(), 12))
        );
        assert_eq!(marker("000000a2 <main>:"), None);
        assert_eq!(marker(""), None);
    }

    #[test]
    fn instructions_need_a_hex_address_and_a_body() {
        assert_eq!(instruction("  a2:\t0c 94 69 00 \tjmp\t0xd2"), Some(0xa2));
        assert_eq!(instruction("00000000 <__vectors>:"), None);
        assert_eq!(instruction("Blink.ino:4"), None);
        assert_eq!(instruction("   ; a comment"), None);
    }

    #[test]
    fn a_line_that_moved_still_resolves_to_its_neighbour() {
        let map = from_objdump(DUMP);
        // Line 3 no longer exists: the closest line wins.
        assert_eq!(address(&map, "Blink.ino", 3), Some(0x100));
        assert_eq!(address(&map, "Blink.ino", 6), Some(0x106));
        assert_eq!(address(&map, "Other.ino", 4), None);
    }

    #[test]
    fn an_address_maps_back_to_the_line_above_it() {
        let map = from_objdump(DUMP);
        assert_eq!(line_at(&map, 0x100, None), Some(("Blink.ino".into(), 4)));
        // An instruction inside a line still belongs to that line.
        assert_eq!(line_at(&map, 0x102, None), Some(("Blink.ino".into(), 4)));
        assert_eq!(line_at(&map, 0x108, None), Some(("Blink.ino".into(), 5)));
        assert_eq!(line_at(&map, 0x100, Some("Other.ino")), None);
        assert_eq!(line_at(&from_objdump(""), 0x10, None), None);
    }

    #[test]
    fn an_empty_dump_gives_an_empty_map() {
        assert!(from_objdump("").is_empty());
        assert_eq!(address(&from_objdump("garbage"), "Blink.ino", 1), None);
    }
}
