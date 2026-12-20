//! A selectable catalog is independent of locally installed toolchains.
use crate::Target;
use std::sync::LazyLock;

const BOARDS: &str = include_str!("boards.tsv");
pub static STARTERS: LazyLock<Vec<Target>> = LazyLock::new(|| {
    BOARDS
        .lines()
        .filter_map(|row| {
            let (id, name) = row.split_once('\t')?;
            Some(Target::arduino(id, name))
        })
        .collect()
});

pub fn base(id: &str) -> String {
    id.split(':').take(3).collect::<Vec<_>>().join(":")
}
pub fn core(id: &str) -> Option<String> {
    let key = base(id);
    STARTERS.iter().find(|b| b.id == key)?;
    Some(key.rsplit_once(':')?.0.to_owned())
}
pub fn index(core: &str) -> Option<&'static str> {
    match core{
 "esp32:esp32"=>Some("https://espressif.github.io/arduino-esp32/package_esp32_index.json"),
 "esp8266:esp8266"=>Some("https://arduino.esp8266.com/stable/package_esp8266com_index.json"),
 "rp2040:rp2040"=>Some("https://github.com/earlephilhower/arduino-pico/releases/download/global/package_rp2040_index.json"),
 _=>None
 }
}
pub fn installed(boards: &[Target], id: &str) -> bool {
    let key = base(id);
    boards.iter().any(|b| b.id == key)
}
pub fn choices(boards: &[Target]) -> Vec<(&Target, bool)> {
    let mut result = Vec::new();
    for b in STARTERS.iter() {
        if let Some(t) = boards.iter().find(|t| t.id == b.id) {
            result.push((t, true));
        } else {
            result.push((b, false));
        }
    }
    result.extend(
        boards
            .iter()
            .filter(|t| !STARTERS.iter().any(|b| b.id == t.id))
            .map(|t| (t, true)),
    );
    result.sort_by_key(|(_, ready)| !*ready);
    result
}
#[test]
fn catalog_is_unique_and_preserves_toolchain_metadata() {
    let mut ids = std::collections::HashSet::new();
    for t in STARTERS.iter() {
        assert_eq!(t.id.split(':').count(), 3);
        assert!(ids.insert(&t.id));
        assert!(!t.name.is_empty());
    }
    assert!(ids.len() >= 60);
    let boards = [
        Target::arduino("arduino:avr:uno", "Installed Uno"),
        Target::arduino("other:arm:custom", "Extra"),
    ];
    let list = choices(&boards);
    assert_eq!(list.len(), ids.len() + 1);
    assert_eq!(list[0].0.name, "Installed Uno");
    assert!(installed(&boards, "arduino:avr:uno:cpu=x"));
}
