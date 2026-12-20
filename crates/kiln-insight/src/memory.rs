//! What takes up flash and RAM in a built firmware file.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use object::{Architecture, Object, ObjectSection, ObjectSymbol, SectionKind, SymbolKind};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Area {
    Flash,
    Ram,
    /// Fast memory for code, found on ESP chips.
    CodeRam,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryItem {
    pub name: String,
    pub size: u64,
    pub area: Area,
    /// Has a start value, which is also stored in flash.
    pub initialised: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MemoryMap {
    /// Bytes of flash, including the start values of variables.
    pub flash: u64,
    /// Bytes of RAM in use before the sketch starts.
    pub ram: u64,
    pub code_ram: u64,
    /// Largest first.
    pub items: Vec<MemoryItem>,
}

impl MemoryMap {
    pub fn total(&self, area: Area) -> u64 {
        match area {
            Area::Flash => self.flash,
            Area::Ram => self.ram,
            Area::CodeRam => self.code_ram,
        }
    }

    /// Everything that takes space in an area, largest first.
    pub fn in_area(&self, area: Area) -> impl Iterator<Item = &MemoryItem> {
        self.items
            .iter()
            .filter(move |item| item.area == area || (area == Area::Flash && item.initialised))
    }

    /// Bytes in an area that no named item accounts for.
    pub fn unnamed(&self, area: Area) -> u64 {
        let named: u64 = self.in_area(area).map(|item| item.size).sum();
        self.total(area).saturating_sub(named)
    }
}

/// Read a firmware ELF file. Names need no debug information.
pub fn memory_map(path: &Path) -> Result<MemoryMap, String> {
    let data = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    read(&data).map_err(|error| format!("{} is not a firmware file: {error}", path.display()))
}

fn read(data: &[u8]) -> object::Result<MemoryMap> {
    let file = object::File::parse(data)?;
    let mut map = MemoryMap::default();
    let mut areas = HashMap::new();
    for section in file.sections() {
        let name = section.name().unwrap_or_default();
        let Some((area, initialised)) =
            place(name, section.kind(), section.address(), file.architecture())
        else {
            continue;
        };
        let size = section.size();
        match area {
            Area::Flash => map.flash += size,
            Area::Ram => map.ram += size,
            Area::CodeRam => map.code_ram += size,
        }
        if initialised {
            map.flash += size;
        }
        areas.insert(section.index(), (area, initialised));
    }
    let mut seen = HashSet::new();
    for symbol in file.symbols() {
        if symbol.size() == 0 || !matches!(symbol.kind(), SymbolKind::Text | SymbolKind::Data) {
            continue;
        }
        let Some(index) = symbol.section_index() else {
            continue;
        };
        let (Some((area, initialised)), Ok(name)) = (areas.get(&index), symbol.name()) else {
            continue;
        };
        // Several names can share one address; count the bytes once.
        if !seen.insert((index, symbol.address())) {
            continue;
        }
        map.items.push(MemoryItem {
            name: readable(name),
            size: symbol.size(),
            area: *area,
            initialised: *initialised,
        });
    }
    map.items
        .sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
    Ok(map)
}

/// Where a section lives while the sketch runs, and whether its start values
/// take flash too.
fn place(
    name: &str,
    kind: SectionKind,
    address: u64,
    architecture: Architecture,
) -> Option<(Area, bool)> {
    let esp = matches!(architecture, Architecture::Xtensa | Architecture::Riscv32);
    if ["eeprom", "fuse", "lock", "dummy"]
        .iter()
        .any(|skip| name.contains(skip))
    {
        // EEPROM and fuses are separate memories; ESP-IDF's dummy sections
        // only reserve address space.
        return None;
    }
    if esp && (name.contains("iram") || matches!(name, ".text" | ".text1")) {
        return Some((Area::CodeRam, true));
    }
    match kind {
        SectionKind::Text => Some((Area::Flash, false)),
        SectionKind::ReadOnlyData | SectionKind::ReadOnlyString => {
            // The ESP8266 copies constants to RAM at start.
            let copied = architecture == Architecture::Xtensa
                && (0x3ff8_0000..0x4000_0000).contains(&address);
            Some(if copied {
                (Area::Ram, true)
            } else {
                (Area::Flash, false)
            })
        }
        SectionKind::Data if name.contains("flash") || name.contains("irom") => {
            Some((Area::Flash, false))
        }
        SectionKind::Data => Some((Area::Ram, true)),
        SectionKind::UninitializedData => Some((Area::Ram, false)),
        _ => None,
    }
}

/// A C++ name as it was written, without the parameter list.
pub(crate) fn readable(name: &str) -> String {
    let options = cpp_demangle::DemangleOptions::new()
        .no_params()
        .no_return_type();
    cpp_demangle::Symbol::new(name)
        .ok()
        .and_then(|symbol| symbol.demangle_with_options(&options).ok())
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use object::{write, BinaryFormat, Endianness, SymbolFlags, SymbolScope};

    /// A small firmware file with one function and two variables.
    pub(crate) fn firmware() -> Vec<u8> {
        let mut file = write::Object::new(BinaryFormat::Elf, Architecture::Avr, Endianness::Little);
        let sections = [
            (".text", SectionKind::Text, "_ZN5Motor3runEi", 60, 100),
            (".data", SectionKind::Data, "greeting", 12, 12),
            (".bss", SectionKind::UninitializedData, "buffer", 256, 300),
            (".eeprom", SectionKind::Data, "saved", 8, 8),
        ];
        for (index, (section, kind, name, size, total)) in sections.into_iter().enumerate() {
            let id = file.add_section(Vec::new(), section.into(), kind);
            if kind == SectionKind::UninitializedData {
                file.append_section_bss(id, total, 1);
            } else {
                file.append_section_data(id, &vec![0; total as usize], 1);
            }
            file.add_symbol(write::Symbol {
                name: name.into(),
                // Unlinked sections all start at 0; keep the symbols apart.
                value: index as u64 * 1_000,
                size,
                kind: if kind == SectionKind::Text {
                    SymbolKind::Text
                } else {
                    SymbolKind::Data
                },
                scope: SymbolScope::Dynamic,
                weak: false,
                section: write::SymbolSection::Section(id),
                flags: SymbolFlags::None,
            });
        }
        file.write().unwrap()
    }

    #[test]
    fn totals_and_names_match_the_file() {
        let map = read(&firmware()).unwrap();
        assert_eq!((map.flash, map.ram), (112, 312));
        let items: Vec<_> = map
            .items
            .iter()
            .map(|item| (item.name.as_str(), item.size, item.area))
            .collect();
        assert_eq!(
            items,
            [
                ("buffer", 256, Area::Ram),
                ("Motor::run", 60, Area::Flash),
                ("greeting", 12, Area::Ram)
            ]
        );
        assert_eq!(map.unnamed(Area::Flash), 40);
        assert_eq!(map.unnamed(Area::Ram), 44);
        assert!(read(b"not a firmware file").is_err());
    }

    #[test]
    fn esp_sections_are_placed_by_how_the_chip_uses_them() {
        use SectionKind::{Data, ReadOnlyData, Text, UninitializedData};
        for (name, kind, address, area) in [
            (".iram0.text", Text, 0x4008_0000, Area::CodeRam),
            (".flash.text", Text, 0x400d_0020, Area::Flash),
            (".flash.rodata", Data, 0x3f40_0020, Area::Flash),
            (".rodata", ReadOnlyData, 0x3ffe_8000, Area::Ram),
            (".dram0.bss", UninitializedData, 0x3ffb_0000, Area::Ram),
        ] {
            let found = place(name, kind, address, Architecture::Xtensa).unwrap();
            assert_eq!(found.0, area, "{name}");
        }
    }
}
