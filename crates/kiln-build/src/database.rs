//! Compile commands for a language server: how every source file is built.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::{BuildError, Result};

#[derive(Clone, Debug)]
pub struct CompileDatabase {
    /// Holds `compile_commands.json`.
    pub folder: PathBuf,
    /// The compilers it names. A language server asks them for their headers.
    pub compilers: Vec<PathBuf>,
}

fn is_source(path: &Path) -> bool {
    let kind = path.extension().and_then(|kind| kind.to_str());
    matches!(
        kind,
        Some("c" | "cc" | "cpp" | "cxx" | "S" | "ino" | "pde" | "h" | "hpp")
    )
}

fn is_sketch(path: &Path) -> bool {
    let kind = path.extension().and_then(|kind| kind.to_str());
    matches!(kind, Some("ino" | "pde"))
}

/// The project's own sources, without what builds and tools put there.
pub(crate) fn sources(root: &Path) -> Vec<PathBuf> {
    fn collect(folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if hidden || path.is_symlink() || found.len() >= 5_000 {
                continue;
            }
            if path.is_dir() {
                if depth < 12 {
                    collect(&path, depth + 1, found);
                }
            } else if is_source(&path) {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    collect(root, 0, &mut found);
    found.sort();
    found
}

/// Flags that only matter for writing an object file, or that other compilers
/// do not know.
fn needed(flag: &str) -> bool {
    !(matches!(flag, "-c" | "-MMD" | "-MD" | "-MP") || flag.contains("lto"))
}

/// The compiler's full name. The Arduino CLI leaves out `.exe`, and a server
/// that wants to ask the compiler something then does not find it.
fn program(compiler: &str) -> String {
    let name = PathBuf::from(compiler);
    if cfg!(windows) && name.extension().is_none() && name.with_extension("exe").is_file() {
        return name.with_extension("exe").to_string_lossy().into_owned();
    }
    compiler.to_owned()
}

/// One entry for `file`, from the compiler and flags of the project.
fn entry(root: &Path, file: &Path, compiler: &str, flags: &[String]) -> Value {
    let mut arguments = vec![program(compiler)];
    arguments.extend(flags.iter().filter(|flag| needed(flag)).cloned());
    if is_sketch(file) {
        // A sketch is C++ that includes the core without saying so.
        arguments.extend(["-x", "c++", "-include", "Arduino.h"].map(str::to_owned));
    }
    let file = file.to_string_lossy();
    arguments.push(file.clone().into_owned());
    json!({"directory": root, "file": file, "arguments": arguments})
}

/// Kiln's own folder in a project, which version control should not see.
pub(crate) fn own_folder(root: &Path) -> Result<()> {
    let folder = root.join(".kiln");
    let note = folder.join(".gitignore");
    if !note.exists() {
        std::fs::create_dir_all(&folder)?;
        std::fs::write(note, "*\n")?;
    }
    Ok(())
}

pub(crate) fn write(folder: &Path, entries: &[Value]) -> Result<CompileDatabase> {
    if entries.is_empty() {
        return Err(BuildError::Backend(
            "the project has no source files to analyse".into(),
        ));
    }
    let text = serde_json::to_string_pretty(entries)?;
    let path = folder.join("compile_commands.json");
    std::fs::create_dir_all(folder)?;
    // Written only when it changed, so a server does not read it for nothing.
    if std::fs::read_to_string(&path).ok().as_deref() != Some(&text) {
        std::fs::write(&path, text)?;
    }
    let compilers: BTreeSet<PathBuf> = entries
        .iter()
        .filter_map(|entry| entry["arguments"][0].as_str())
        .map(PathBuf::from)
        .collect();
    Ok(CompileDatabase {
        folder: folder.to_path_buf(),
        compilers: compilers.into_iter().collect(),
    })
}

/// The Arduino CLI's commands are about its own copy of a sketch. Say the same
/// about the files people edit.
pub(crate) fn from_arduino(root: &Path, commands: &Value) -> Vec<Value> {
    let commands = commands.as_array().map(Vec::as_slice).unwrap_or_default();
    let strings = |entry: &Value| -> Vec<String> {
        let arguments = entry["arguments"].as_array().into_iter().flatten();
        arguments
            .filter_map(|argument| argument.as_str().map(str::to_owned))
            .collect()
    };
    let Some(main) = commands.iter().find(|entry| {
        entry["file"]
            .as_str()
            .is_some_and(|file| file.ends_with(".ino.cpp"))
    }) else {
        return Vec::new();
    };
    let copy = main["file"].as_str().unwrap_or_default();
    let arguments = strings(main);
    let Some((compiler, rest)) = arguments.split_first() else {
        return Vec::new();
    };
    let mut flags = Vec::new();
    let mut rest = rest.iter();
    while let Some(argument) = rest.next() {
        if argument == "-o" {
            rest.next();
        } else if argument != copy {
            flags.push(argument.clone());
        }
    }
    // Headers of the sketch folder are found next to the file itself.
    sources(root)
        .iter()
        .map(|file| entry(root, file, compiler, &flags))
        .collect()
}

/// From what `pio project metadata` prints.
pub(crate) fn from_platformio(root: &Path, metadata: &Value) -> Vec<Value> {
    let list = |value: &Value| -> Vec<String> {
        let items = value.as_array().into_iter().flatten();
        items
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect()
    };
    let Some(compiler) = metadata["cxx_path"].as_str() else {
        return Vec::new();
    };
    let mut flags = list(&metadata["cxx_flags"]);
    flags.extend(
        list(&metadata["defines"])
            .into_iter()
            .map(|define| format!("-D{define}")),
    );
    for group in ["build", "compatlib"] {
        for folder in list(&metadata["includes"][group]) {
            let flag = format!("-I{folder}");
            if !flags.contains(&flag) {
                flags.push(flag);
            }
        }
    }
    sources(root)
        .iter()
        .map(|file| entry(root, file, compiler, &flags))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sketch_gets_the_command_of_its_copy() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::write(root.join("Blink.ino"), "").unwrap();
        std::fs::write(root.join("motor.cpp"), "").unwrap();
        std::fs::create_dir(root.join(".kiln")).unwrap();
        std::fs::write(root.join(".kiln/copy.cpp"), "").unwrap();
        let commands = json!([
            {"file": "core/main.cpp", "arguments": ["g++", "core/main.cpp"]},
            {"file": "b/Blink.ino.cpp", "arguments":
                ["avr-g++", "-c", "-flto", "-mmcu=x", "-Icore", "b/Blink.ino.cpp", "-o", "b/x.o"]}
        ]);
        let found = from_arduino(root, &commands);
        assert_eq!(found.len(), 2);
        let arguments = found[0]["arguments"].as_array().unwrap();
        let arguments: Vec<_> = arguments.iter().filter_map(Value::as_str).collect();
        assert_eq!(arguments[..3], ["avr-g++", "-mmcu=x", "-Icore"]);
        assert_eq!(arguments[3..7], ["-x", "c++", "-include", "Arduino.h"]);
        assert!(arguments[7].ends_with("Blink.ino"));
        assert_eq!(found[1]["arguments"].as_array().unwrap().len(), 4);

        let written = write(&root.join(".kiln/lsp"), &found).unwrap();
        assert_eq!(written.compilers, [PathBuf::from("avr-g++")]);
        assert!(written.folder.join("compile_commands.json").is_file());
    }

    #[test]
    fn platformio_metadata_becomes_commands() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("src")).unwrap();
        std::fs::write(folder.path().join("src/main.cpp"), "").unwrap();
        let metadata = json!({
            "cxx_path": "/t/avr-g++", "cxx_flags": ["-Os", "-fno-fat-lto-objects"],
            "defines": ["F_CPU=16000000L"],
            "includes": {"build": ["/core"], "compatlib": ["/core", "/wire"]}
        });
        let found = from_platformio(folder.path(), &metadata);
        let arguments = found[0]["arguments"].as_array().unwrap();
        let arguments: Vec<_> = arguments.iter().filter_map(Value::as_str).collect();
        let expected = [
            "/t/avr-g++",
            "-Os",
            "-DF_CPU=16000000L",
            "-I/core",
            "-I/wire",
        ];
        assert_eq!(arguments[..5], expected);
    }
}
