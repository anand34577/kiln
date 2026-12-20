//! Finding the compiler tools a project needs, without asking the user.
//!
//! A packaged Kiln carries its own Arduino data folder, so the tools that ship
//! with it are found first. PlatformIO and a system Arduino installation are
//! searched after that, and `PATH` last.

use std::{
    env,
    path::{Path, PathBuf},
    sync::LazyLock,
};

/// Where a tool can live, in the order worth trying. `None` entries are
/// folders that do not exist on this computer.
fn roots() -> Vec<PathBuf> {
    let mut places = Vec::new();
    if let Some(home) = directories::BaseDirs::new() {
        let home = home.home_dir();
        let platformio = env::var_os("PLATFORMIO_CORE_DIR")
            .map_or_else(|| home.join(".platformio"), PathBuf::from);
        places.push(platformio);
        for arduino in [
            directories::BaseDirs::new()
                .map(|dirs| dirs.data_local_dir().join("Arduino15"))
                .unwrap_or_default(),
            home.join(".arduino15"),
            home.join("Library/Arduino15"),
        ] {
            places.push(arduino);
        }
    }
    // bins() is searched in reverse order. Prefer the active private kit.
    if let Some(data) = env::var_os("ARDUINO_DIRECTORIES_DATA")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        places.push(data);
    }
    if let Some((_, root)) = crate::starter::active() {
        places.push(root.join("data"));
    }
    places
}

/// `bin` folders of every tool a tool manager has installed.
fn bins() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots() {
        // Arduino layout: packages/<vendor>/tools/<tool>/<version>/bin
        for vendor in children(&root.join("packages")) {
            for tool in children(&vendor.join("tools")) {
                for version in children(&tool) {
                    found.push(version.join("bin"));
                }
                found.push(tool.join("bin"));
            }
        }
        // PlatformIO layout: packages/<tool>/bin
        for tool in children(&root.join("packages")) {
            found.push(tool.join("bin"));
        }
        found.push(root.join("bin"));
    }
    found
}

fn children(folder: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

fn binary(name: &str) -> String {
    format!("{name}{}", env::consts::EXE_SUFFIX)
}

/// Every place a named tool was found, best first.
pub fn find_all(name: &str) -> Vec<PathBuf> {
    let file = binary(name);
    let mut found = Vec::new();
    // A newer version of a tool sorts last, so it is tried first.
    for bin in bins().into_iter().rev() {
        let path = bin.join(&file);
        if path.is_file() {
            found.push(path);
        }
    }
    if let Some(path) = env::var_os("PATH") {
        for folder in env::split_paths(&path) {
            let path = folder.join(&file);
            if path.is_file() {
                found.push(path);
            }
        }
    }
    found
}

/// The tool to use, or `None` when this computer has none.
pub fn find(name: &str) -> Option<PathBuf> {
    find_all(name).into_iter().next()
}

/// The folders searched, for a message that tells the user what was tried.
pub fn searched() -> Vec<PathBuf> {
    let mut places = bins();
    if let Some(path) = env::var_os("PATH") {
        places.extend(env::split_paths(&path));
    }
    places
}

/// A tool's name and where it was found, or nothing.
type Answer = (String, Option<PathBuf>);

/// Remembers an expensive search for the length of one run.
static CACHE: LazyLock<parking_lot::Mutex<Vec<Answer>>> =
    LazyLock::new(|| parking_lot::Mutex::new(Vec::new()));

/// `find`, asked at most once per tool per run.
pub fn cached(name: &str) -> Option<PathBuf> {
    if let Some((_, found)) = CACHE.lock().iter().find(|(tool, _)| tool == name) {
        return found.clone();
    }
    let found = find(name);
    CACHE.lock().push((name.to_owned(), found.clone()));
    found
}

/// Forget the answers, after the user changes a tool path or installs a core.
pub fn forget() {
    CACHE.lock().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_that_is_nowhere_is_not_invented() {
        assert_eq!(cached("kiln-no-such-tool-anywhere"), None);
        forget();
    }

    #[test]
    fn the_binary_name_carries_the_platform_suffix() {
        assert_eq!(
            binary("avr-objdump"),
            format!("avr-objdump{}", env::consts::EXE_SUFFIX)
        );
    }

    #[test]
    fn every_search_folder_is_a_bin_folder_or_a_root() {
        for place in searched() {
            assert!(place.is_absolute() || place.starts_with("."), "{place:?}");
        }
    }
}
