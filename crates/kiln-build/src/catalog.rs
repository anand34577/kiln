//! A selectable catalog is independent of locally installed toolchains.
use crate::Target;
use std::{collections::HashMap, sync::LazyLock};

const BOARDS: &str = include_str!("boards.tsv");
const ESP_BOARDS: &str = include_str!("esp32.tsv");
pub const ESP_CORE: &str = "esp32:esp32";
static ESP_CHIPS: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    ESP_BOARDS
        .lines()
        .skip(1)
        .map(|row| {
            let (id, rest) = row.split_once('\t').unwrap();
            (id, rest.split_once('\t').unwrap().1)
        })
        .collect()
});

pub static ESP_FAMILIES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let mut chips: Vec<_> = ESP_CHIPS.values().copied().collect();
    chips.sort_unstable();
    chips.dedup();
    chips
});

pub fn chip_label(chip: &str) -> String {
    match chip.strip_prefix("esp32") {
        Some("") => "ESP32 classic".into(),
        Some(suffix) => format!("ESP32-{}", suffix.to_ascii_uppercase()),
        None => chip.into(),
    }
}

pub fn esp_chip(fqbn: &str) -> Option<&'static str> {
    let id = fqbn
        .match_indices(':')
        .nth(2)
        .map_or(fqbn, |(end, _)| &fqbn[..end]);
    if id == "arduino:esp32:nano_nora" {
        return Some("esp32s3");
    }
    ESP_CHIPS.get(id).copied()
}

pub fn is_esp32(fqbn: &str) -> bool {
    fqbn.split(':').nth(1) == Some("esp32")
}

pub fn matches(target: &Target, query: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let chip = esp_chip(&target.id);
    let key = |value: &str| {
        value
            .chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect::<String>()
    };
    let haystack = key(&format!(
        "{} {} {}",
        target.name,
        target.id,
        chip.unwrap_or_default()
    ));
    query.split_whitespace().all(|term| {
        let term = key(term);
        if let Some(chip) = chip {
            if term != "esp32" && ESP_FAMILIES.contains(&term.as_str()) {
                return chip == term;
            }
        }
        haystack.contains(&term)
    })
}

pub static STARTERS: LazyLock<Vec<Target>> = LazyLock::new(|| {
    BOARDS
        .lines()
        .chain(ESP_BOARDS.lines().skip(1))
        .filter_map(|row| {
            let (id, name) = row.split_once('\t')?;
            Some(Target::arduino(id, name.split('\t').next()?))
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
    let mut installed: HashMap<_, _> = boards.iter().map(|b| (b.id.as_str(), b)).collect();
    let mut result = Vec::with_capacity(STARTERS.len() + boards.len());
    let mut missing = Vec::new();
    for board in STARTERS.iter() {
        if let Some(found) = installed.remove(board.id.as_str()) {
            result.push((found, true));
        } else {
            missing.push((board, false));
        }
    }
    for board in boards {
        if installed.remove(board.id.as_str()).is_some() {
            result.push((board, true));
        }
    }
    result.extend(missing);
    result
}

#[test]
fn espressif_catalog_covers_visible_models_and_preserves_case() {
    assert_eq!(ESP_CHIPS.len(), 423);
    for chip in [
        "esp32", "esp32s2", "esp32s3", "esp32s31", "esp32c3", "esp32c5", "esp32c6", "esp32h2",
        "esp32p4",
    ] {
        let id = format!("esp32:esp32:{chip}:FlashSize=4M");
        assert_eq!(esp_chip(&id), Some(chip));
        assert_eq!(core(&id).as_deref(), Some(ESP_CORE));
    }
    for hidden in ["esp32_family", "esp32c2", "esp32c61"] {
        assert!(core(&format!("esp32:esp32:{hidden}")).is_none());
    }
    let board = STARTERS
        .iter()
        .find(|b| b.id == "esp32:esp32:XIAO_ESP32S3")
        .unwrap();
    assert!(matches(board, "esp32-s3 xiao"));
    assert!(!matches(board, "esp32-s31"));
    assert_eq!(esp_chip("arduino:esp32:nano_nora"), Some("esp32s3"));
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
