//! Tools that explain the project instead of changing it.

use std::{path::PathBuf, time::Duration};

use kiln_insight::{
    crash::{crash, Crash},
    explain::explain,
    memory::{memory_map, Area, MemoryMap},
    pins::{self, pin_report, Board, PinReport},
    source::{definitions, references, symbols, Symbol, SymbolKind},
    SourceFile,
};
use kiln_project::ProjectKind;
use kiln_serial::available_ports;
use serde::Serialize;
use serde_json::{json, Map, Value};

use super::{optional_string, optional_usize, path_string, required_string, ToolRegistry};
use crate::ToolError;

/// Files above this size are data, not source.
const MAX_SOURCE_BYTES: u64 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Good,
    Attention,
    Problem,
}

/// One line of the setup check.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub health: Health,
    pub detail: String,
    /// What to do about it, when something is wrong.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

impl Check {
    fn good(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            health: Health::Good,
            detail: detail.into(),
            fix: None,
        }
    }

    fn bad(name: &'static str, health: Health, detail: impl Into<String>, fix: &str) -> Self {
        Self {
            name,
            health,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }
}

impl ToolRegistry {
    /// The project's text files as they are now, unsaved edits included.
    pub fn sources(&self) -> Result<Vec<SourceFile>, ToolError> {
        let mut sources = Vec::new();
        for relative in self.project.files()? {
            let path = self.project.root().join(&relative);
            if std::fs::metadata(&path).map_or(true, |file| file.len() > MAX_SOURCE_BYTES) {
                continue;
            }
            if let Ok(text) = self.current_text(&relative) {
                sources.push(SourceFile::new(path_string(&relative), text));
            }
        }
        Ok(sources)
    }

    /// The selected board, when its pins are known.
    pub fn board(&self) -> Result<Option<&'static Board>, ToolError> {
        let target = self.lock_default_target()?.clone();
        if let Some(fqbn) = target.fqbn {
            return Ok(pins::board(&fqbn));
        }
        let Ok(ini) = self.project.read_file("platformio.ini") else {
            return Ok(None);
        };
        let environment = target
            .environment
            .filter(|environment| environment != "default")
            .or_else(|| kiln_build::parse_environments(&ini).into_iter().next());
        Ok(environment
            .and_then(|environment| pins::platformio_board(&ini, &environment))
            .and_then(|board| pins::board(&board)))
    }

    pub fn pins(&self) -> Result<PinReport, ToolError> {
        Ok(pin_report(&self.sources()?, self.board()?))
    }

    /// The ELF file of the last build in this session, or of an earlier one.
    pub fn firmware(&self) -> Result<Option<PathBuf>, ToolError> {
        let built = self.lock_last_build()?.as_ref().and_then(|build| {
            let elf = |path: &&PathBuf| path.extension().is_some_and(|kind| kind == "elf");
            build.artifacts.iter().find(elf).cloned()
        });
        if built.as_ref().is_some_and(|path| path.is_file()) {
            return Ok(built);
        }
        let root = self.project.root();
        let target = self.lock_default_target()?.clone();
        let folder = match self.project.kind() {
            ProjectKind::MicroPython => return Ok(None),
            ProjectKind::Arduino => {
                kiln_build::BuildRequest::new(root.to_path_buf(), target).build_dir
            }
            ProjectKind::PlatformIo => {
                let build = root.join(".pio/build");
                match target.environment.filter(|name| name != "default") {
                    Some(environment) => build.join(environment),
                    None => build,
                }
            }
        };
        Ok(kiln_build::collect_artifacts(&folder)
            .into_iter()
            .filter(|path| path.extension().is_some_and(|kind| kind == "elf"))
            .max_by_key(|path| {
                std::fs::metadata(path)
                    .and_then(|file| file.modified())
                    .ok()
            }))
    }

    pub fn memory(&self) -> Result<MemoryMap, ToolError> {
        let firmware = self.firmware()?.ok_or_else(|| {
            ToolError::InvalidArguments("There is no built firmware yet. Compile first.".into())
        })?;
        memory_map(&firmware).map_err(ToolError::Internal)
    }

    pub fn crash(&self, serial: &str) -> Result<Option<Crash>, ToolError> {
        Ok(crash(serial, self.firmware()?.as_deref()))
    }

    /// Check everything a build and upload need. Starts the toolchain, changes
    /// nothing and installs nothing.
    pub async fn doctor(&self) -> Result<Vec<Check>, ToolError> {
        let mut checks = Vec::new();
        let backend = self.backend()?;
        let (tool, setting) = match self.project.kind() {
            ProjectKind::MicroPython => ("Python", "Install Python 3 for syntax checks."),
            ProjectKind::Arduino => (
                "Arduino CLI",
                "Install Arduino CLI, or set its path in Preferences, Build.",
            ),
            ProjectKind::PlatformIo => (
                "PlatformIO",
                "Install PlatformIO Core, or set its path in Preferences, Build.",
            ),
        };
        let limit = Duration::from_secs(30);
        let found = match tokio::time::timeout(limit, backend.version()).await {
            Ok(Ok(version)) => {
                checks.push(Check::good(tool, version));
                true
            }
            Ok(Err(error)) => {
                checks.push(Check::bad(
                    tool,
                    Health::Problem,
                    error.to_string(),
                    setting,
                ));
                false
            }
            Err(_) => {
                checks.push(Check::bad(
                    tool,
                    Health::Problem,
                    "It did not answer in 30 seconds.",
                    setting,
                ));
                false
            }
        };

        let target = self.lock_default_target()?.clone();
        if found && self.project.kind() == ProjectKind::Arduino {
            let fqbn = target.fqbn.unwrap_or_default();
            // Options after the third part do not change which board it is.
            let board = fqbn.splitn(4, ':').take(3).collect::<Vec<_>>().join(":");
            let installed = backend.targets(self.project.root()).await;
            checks.push(match installed {
                Ok(targets) if targets.iter().any(|t| t.fqbn.as_deref() == Some(&board)) => {
                    Check::good("Board", format!("{fqbn} is installed"))
                }
                Ok(_) => Check::bad(
                    "Board",
                    Health::Problem,
                    format!("Support for {fqbn} is not installed."),
                    "Install its platform in Boards and libraries, or choose another board.",
                ),
                Err(error) => Check::bad(
                    "Board",
                    Health::Problem,
                    error.to_string(),
                    "Run Arduino CLI once in the terminal to see the full message.",
                ),
            });
        } else if self.project.kind() == ProjectKind::PlatformIo {
            let ini = self.project.read_file("platformio.ini").unwrap_or_default();
            let environments = kiln_build::parse_environments(&ini);
            checks.push(if environments.is_empty() {
                Check::bad(
                    "Environment",
                    Health::Problem,
                    "platformio.ini has no [env:…] section.",
                    "Add one with a platform, a board and framework = arduino.",
                )
            } else {
                Check::good("Environment", environments.join(", "))
            });
            if !backend.builds_allowed() {
                checks.push(Check::bad(
                    "Permission",
                    Health::Problem,
                    "PlatformIO builds are off because they may download packages.",
                    "Review platformio.ini, then allow PlatformIO builds in Preferences.",
                ));
            }
        }

        let port = self
            .lock_default_port()?
            .clone()
            .filter(|port| !port.is_empty());
        let ports = available_ports()?;
        let listed = || {
            let names: Vec<_> = ports.iter().map(|port| port.name.as_str()).collect();
            names.join(", ")
        };
        checks.push(match port {
            _ if ports.is_empty() => Check::bad(
                "Port",
                Health::Attention,
                "No serial port was found. You can still compile.",
                "Connect the board with a USB data cable. Boards with a CH340 or CP2102 chip may need a driver.",
            ),
            Some(port) if ports.iter().any(|found| found.name == port) => {
                Check::good("Port", format!("{port} is connected"))
            }
            Some(port) => Check::bad(
                "Port",
                Health::Attention,
                format!("{port} is not connected. Found: {}", listed()),
                "Reconnect the board or choose another port.",
            ),
            None => Check::bad(
                "Port",
                Health::Attention,
                format!("None chosen. Found: {}", listed()),
                "Choose a port before uploading.",
            ),
        });

        let sources = self.sources()?;
        if self.project.kind() == ProjectKind::MicroPython {
            let remote = kiln_build::CommandSpec::new("mpremote").arg("version");
            checks.push(
                match tokio::time::timeout(limit, kiln_build::run_capture(&remote)).await {
                    Ok(Ok(r)) if r.success => Check::good("mpremote", r.output.trim()),
                    _ => Check::bad(
                        "mpremote",
                        Health::Attention,
                        "Device transfer unavailable",
                        "Install mpremote on PATH to deploy Python modules.",
                    ),
                },
            );
            return Ok(checks);
        }
        let missing: Vec<_> = ["setup", "loop"]
            .into_iter()
            .filter(|name| {
                !definitions(&sources, name)
                    .iter()
                    .any(|found| found.kind == SymbolKind::Function)
            })
            .collect();
        checks.push(if missing.is_empty() {
            Check::good("Sketch", "setup() and loop() are in place")
        } else {
            Check::bad(
                "Sketch",
                Health::Attention,
                format!("{}() is missing.", missing.join("() and ")),
                "Every Arduino sketch needs both, even when one is empty.",
            )
        });
        let report = pin_report(&sources, self.board()?);
        let problems = report
            .issues
            .iter()
            .filter(|issue| issue.level != pins::Level::Note)
            .count();
        checks.push(match (report.board, problems) {
            (None, _) => Check::good(
                "Pins",
                "Kiln has no pin table for this board, so pins are listed but not checked",
            ),
            (Some(board), 0) => Check::good("Pins", format!("No conflicts on {board}")),
            (Some(board), count) => Check::bad(
                "Pins",
                Health::Attention,
                format!("{count} to look at on {board}"),
                "Open Pins to see each one.",
            ),
        });
        Ok(checks)
    }

    pub(super) fn overview(&self) -> Result<Value, ToolError> {
        let sources = self.sources()?;
        let pins = pin_report(&sources, self.board()?);
        let build = self.lock_last_build()?.as_ref().map(|build| {
            json!({
                "success": build.success,
                "diagnostics": build.diagnostics.len(),
                "size": build.size,
            })
        });
        let mut value = self.project_info()?;
        value["symbols"] = json!(outline(&sources, 200));
        value["pins"] = json!(pins
            .pins
            .iter()
            .map(|pin| json!({"pin": pin.label, "name": pin.name, "modes": pin.modes}))
            .collect::<Vec<_>>());
        value["pin_issues"] = json!(pins.issues);
        value["last_build"] = json!(build);
        Ok(value)
    }

    pub(super) fn outline(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let path = optional_string(arguments, "path")?;
        let mut sources = self.sources()?;
        if let Some(path) = path {
            sources.retain(|file| file.path == path.replace('\\', "/"));
            if sources.is_empty() {
                return Err(ToolError::InvalidArguments(format!("{path} was not found")));
            }
        }
        Ok(json!({ "symbols": outline(&sources, 500) }))
    }

    pub(super) fn find_symbol(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let name = required_string(arguments, "name")?;
        let sources = self.sources()?;
        let mut references = references(&sources, &name);
        let total = references.len();
        references.truncate(200);
        Ok(json!({
            "definitions": definitions(&sources, &name),
            "references": references,
            "total_references": total,
        }))
    }

    pub(super) fn memory_report(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let limit = optional_usize(arguments, "limit")?
            .unwrap_or(20)
            .clamp(1, 200);
        let map = self.memory()?;
        let largest = |area| map.in_area(area).take(limit).collect::<Vec<_>>();
        Ok(json!({
            "flash_bytes": map.flash,
            "ram_bytes": map.ram,
            "code_ram_bytes": map.code_ram,
            "largest_in_flash": largest(Area::Flash),
            "largest_in_ram": largest(Area::Ram),
            "unnamed_flash_bytes": map.unnamed(Area::Flash),
            "unnamed_ram_bytes": map.unnamed(Area::Ram),
        }))
    }

    pub(super) fn explain_text(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let text = required_string(arguments, "text")?;
        let found: Vec<_> = text
            .lines()
            .filter_map(|line| Some(json!({"line": line.trim(), "explanation": explain(line)?})))
            .take(20)
            .collect();
        Ok(json!({ "explanations": found }))
    }

    pub(super) fn decode_crash(&self, arguments: &Map<String, Value>) -> Result<Value, ToolError> {
        let text = required_string(arguments, "text")?;
        Ok(json!({ "crash": self.crash(&text)? }))
    }
}

fn outline(sources: &[SourceFile], limit: usize) -> Vec<Symbol> {
    sources
        .iter()
        .filter(|file| SourceFile::is_code(&file.path))
        .flat_map(symbols)
        .take(limit)
        .collect()
}
