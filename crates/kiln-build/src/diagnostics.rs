use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use regex::Regex;

use crate::{Diagnostic, DiagnosticSeverity, SizeReport};

fn diagnostic_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(r"^(?P<path>.*):(?P<line>\d+):(?P<column>\d+):\s*(?P<severity>fatal error|error|warning|note):\s*(?P<message>.*)$")
            .expect("the diagnostics regex is valid")
    })
}

pub fn parse_diagnostics(output: &str) -> Vec<Diagnostic> {
    output
        .lines()
        .filter_map(|line| {
            let captures = diagnostic_regex().captures(line)?;
            let severity = match captures.name("severity")?.as_str() {
                "warning" => DiagnosticSeverity::Warning,
                "note" => DiagnosticSeverity::Note,
                _ => DiagnosticSeverity::Error,
            };
            Some(Diagnostic {
                path: captures
                    .name("path")
                    .map(|path| normalize_path(path.as_str())),
                line: captures.name("line")?.as_str().parse().ok(),
                column: captures.name("column")?.as_str().parse().ok(),
                severity,
                message: captures.name("message")?.as_str().to_string(),
            })
        })
        .collect()
}

/// Arduino's preprocessor appends `.cpp` to the generated sketch file.
pub fn normalize_path(path: &str) -> PathBuf {
    let normalized = path;
    if let Some(without_cpp) = normalized.strip_suffix(".ino.cpp") {
        return PathBuf::from(format!("{without_cpp}.ino"));
    }
    PathBuf::from(path)
}

pub fn parse_size_report(output: &str) -> SizeReport {
    let mut report = SizeReport::default();
    for line in output.lines() {
        parse_arduino_size_line(line, &mut report);
        parse_platformio_size_line(line, &mut report);
    }
    report
}

fn parse_arduino_size_line(line: &str, report: &mut SizeReport) {
    static SKETCH: OnceLock<Regex> = OnceLock::new();
    static GLOBALS: OnceLock<Regex> = OnceLock::new();
    let sketch = SKETCH.get_or_init(|| {
        Regex::new(r"Sketch uses\s+(\d+)\s+bytes.*?(?:of|Maximum is)\s+(\d+)\s+bytes").unwrap()
    });
    let globals = GLOBALS.get_or_init(|| {
        Regex::new(r"Global variables use\s+(\d+)\s+bytes.*?(?:of|Maximum is)\s+(\d+)\s+bytes")
            .unwrap()
    });
    if let Some(captures) = sketch.captures(line) {
        report.flash_used = captures[1].parse().ok();
        report.flash_total = captures[2].parse().ok();
    }
    if let Some(captures) = globals.captures(line) {
        report.ram_used = captures[1].parse().ok();
        report.ram_total = captures[2].parse().ok();
    }
}

fn parse_platformio_size_line(line: &str, report: &mut SizeReport) {
    static MEMORY: OnceLock<Regex> = OnceLock::new();
    let regex = MEMORY.get_or_init(|| {
        Regex::new(
            r"(?P<kind>RAM|Flash):.*?used\s+(?P<used>\d+)\s+bytes\s+from\s+(?P<total>\d+)\s+bytes",
        )
        .unwrap()
    });
    let Some(captures) = regex.captures(line) else {
        return;
    };
    let used = captures["used"].parse().ok();
    let total = captures["total"].parse().ok();
    match &captures["kind"] {
        "RAM" => {
            report.ram_used = used;
            report.ram_total = total;
        }
        "Flash" => {
            report.flash_used = used;
            report.flash_total = total;
        }
        _ => {}
    }
}

pub fn collect_artifacts(build_dir: &Path) -> Vec<PathBuf> {
    let mut artifacts = Vec::new();
    collect_artifacts_inner(build_dir, &mut artifacts);
    artifacts.sort();
    artifacts
}

fn collect_artifacts_inner(directory: &Path, artifacts: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            collect_artifacts_inner(&path, artifacts);
            continue;
        }
        let supported = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| matches!(extension, "elf" | "hex" | "bin" | "uf2" | "map"));
        if supported {
            artifacts.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_gcc_diagnostics() {
        let output = r"C:\src\Blink\Blink.ino:12:5: error: expected ';' before 'digitalWrite'
C:\src\Blink\Blink.ino:9:2: warning: unused variable 'x'";
        let diagnostics = parse_diagnostics(output);
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].line, Some(12));
        assert_eq!(diagnostics[0].severity, DiagnosticSeverity::Error);
        assert_eq!(diagnostics[1].severity, DiagnosticSeverity::Warning);
    }

    #[test]
    fn maps_generated_ino_cpp_back_to_the_sketch() {
        assert_eq!(
            normalize_path("C:\\tmp\\Blink.ino.cpp"),
            PathBuf::from("C:\\tmp\\Blink.ino")
        );
    }

    #[test]
    fn parses_arduino_and_platformio_sizes() {
        let arduino = parse_size_report(
            "Sketch uses 1234 bytes (4%) of program storage space. Maximum is 32256 bytes.\nGlobal variables use 123 bytes (6%) of dynamic memory, leaving 1925 bytes for local variables. Maximum is 2048 bytes.",
        );
        assert_eq!(arduino.flash_used, Some(1234));
        assert_eq!(arduino.flash_total, Some(32256));
        assert_eq!(arduino.ram_used, Some(123));
        assert_eq!(arduino.ram_total, Some(2048));
        let pio = parse_size_report("RAM:   [==        ]  12.0% (used 1234 bytes from 8192 bytes)\nFlash: [=         ]  10.0% (used 5678 bytes from 65536 bytes)");
        assert_eq!(pio.ram_used, Some(1234));
        assert_eq!(pio.ram_total, Some(8192));
        assert_eq!(pio.flash_used, Some(5678));
    }
}
