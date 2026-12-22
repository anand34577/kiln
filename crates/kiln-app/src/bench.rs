use crate::app::KilnApp;
use crate::components::{combo, text_button, ButtonKind};
use crate::theme::{SPACE_MD, SPACE_SM, SPACE_XS};
use crate::views::caption;
use kiln_build::{run_streaming, CommandSpec};
use kiln_core::{JobKind, JobStatus};
use kiln_project::ProjectKind;
use serde::Deserialize;
use std::{
    io::Write,
    path::Path,
    sync::mpsc::{channel, Receiver, TryRecvError},
};

#[derive(Deserialize)]
struct Menu {
    option: String,
    option_label: String,
    values: Vec<Choice>,
}
#[derive(Deserialize)]
struct Choice {
    value: String,
    value_label: String,
    #[serde(default)]
    selected: bool,
}
#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    config_options: Vec<Menu>,
}
enum Task {
    Pin(String),
    Tests,
    Simulate(std::path::PathBuf),
}
type Pending = (Task, u64, Receiver<Result<String, String>>);
enum BoardOptions {
    Loading(Receiver<Result<Details, String>>),
    Ready(Details),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct Bench {
    pending: Option<Pending>,
    options: Option<(String, BoardOptions)>,
    pub(crate) output: String,
    filter: String,
    pub simulate_next: bool,
    expected: String,
    analog: u16,
}
use kiln_build::catalog::base;

fn explicit_option<'a>(id: &'a str, key: &str) -> Option<&'a str> {
    id.splitn(4, ':')
        .nth(3)?
        .split(',')
        .filter_map(|item| item.split_once('='))
        .find_map(|(option, value)| (option == key).then_some(value))
}
fn set(id: &str, key: &str, value: &str) -> String {
    let mut fields: Vec<_> = id
        .splitn(4, ':')
        .nth(3)
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty() && s.split('=').next() != Some(key))
        .collect();
    let new = format!("{key}={value}");
    fields.push(&new);
    format!("{}:{}", base(id), fields.join(","))
}
fn pin(root: &Path, id: &str, text: &str) -> anyhow::Result<()> {
    let start = text
        .lines()
        .position(|s| s == "profiles:")
        .ok_or_else(|| anyhow::anyhow!("CLI returned no build profile"))?;
    let lines: Vec<_> = text
        .lines()
        .skip(start)
        .take_while(|l| *l == "profiles:" || l.starts_with("  "))
        .collect();
    anyhow::ensure!(
        lines.get(2) == Some(&format!("    fqbn: {id}").as_str())
            && lines
                .iter()
                .any(|l| l.starts_with("      - platform: ") && l.contains(" (")),
        "Unexpected profile from Arduino CLI"
    );
    let name = lines[1].trim().trim_end_matches(':');
    let data = format!(
        "# Kiln pinned build\ndefault_profile: {name}\n{}\n",
        lines.join("\n")
    );
    std::fs::File::create_new(root.join("sketch.yaml"))?.write_all(data.as_bytes())?;
    Ok(())
}
impl KilnApp {
    fn launch(&mut self, task: Task, cmd: CommandSpec) {
        if self.busy || self.agent_busy || self.packages.running {
            return;
        }
        if let Err(e) = self.save_changes() {
            self.error = Some(e.to_string());
            return;
        }
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        let bound = cmd
            .args
            .iter()
            .any(|a| a == "--upload-port")
            .then(|| (self.selected_port.clone(), self.studio.cfg.selected.clone()));
        let (tx, rx) = channel();
        let job = self.jobs.start(JobKind::Other);
        let sim = match &task {
            Task::Simulate(path) => Some(path.clone()),
            _ => None,
        };
        self.bench.pending = Some((task, job.id(), rx));
        self.busy = true;
        self.status = "Running project tools…".into();
        self.error = None;
        self.handle.spawn(async move {
            let result = async {
                let _lock = root
                    .as_deref()
                    .map(kiln_build::backend::project_lock)
                    .transpose()?;
                let _lease;
                if let Some((port, key)) = bound {
                    _lease = kiln_serial::identity::reserve(&port)
                        .map_err(|e| kiln_build::BuildError::InvalidRequest(e.to_string()))?;
                    kiln_serial::identity::confirm(
                        &port,
                        (!key.is_empty()).then_some(key.as_str()),
                    )
                    .map_err(|e| kiln_build::BuildError::InvalidRequest(e.to_string()))?;
                }
                run_streaming(&cmd, Some(job.clone()), job.cancellation()).await
            }
            .await;
            let answer = match result {
                Ok(p) if p.success && sim.is_some() => {
                    let path = sim.unwrap_or_default();
                    let worker = job.clone();
                    tokio::task::spawn_blocking(move || simulate(&path, &worker))
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                        .map(|s| format!("AVR simulation · last compiled test binary\n{s}"))
                        .map_err(|e| format!("{}\n{e}", p.output))
                }
                Ok(p) if p.success => Ok(p.output),
                Ok(p) => Err(p.output),
                Err(e) => Err(e.to_string()),
            };
            job.finish(
                if job.is_cancelled() {
                    JobStatus::Cancelled
                } else if answer.is_ok() {
                    JobStatus::Succeeded
                } else {
                    JobStatus::Failed
                },
                None,
            );
            let _ = tx.send(answer);
        });
    }
    pub(crate) fn poll_bench(&mut self) {
        let Some((_, _, rx)) = &self.bench.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(_) => Err("Worker stopped".into()),
        };
        let (task, _, _) = self.bench.pending.take().unwrap();
        self.busy = false;
        let tests = matches!(task, Task::Tests | Task::Simulate(_));
        let result = result.and_then(|out| match task {
            Task::Pin(id) => pin(self.project.as_ref().unwrap().root(), &id, &out)
                .map(|_| {
                    self.refresh_files();
                    "Pinned board and libraries in sketch.yaml"
                })
                .map_err(|e| e.to_string()),
            Task::Tests | Task::Simulate(_) => {
                self.bench.output = format!("Completed\n{out}");
                Ok("Tests completed")
            }
        });
        match result {
            Ok(msg) => self.status = msg.into(),
            Err(e) => {
                self.status = "Task failed".into();
                if tests {
                    self.bench.output = format!("Failed\n{e}");
                }
                self.error = Some(
                    e.lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("Task failed")
                        .chars()
                        .take(240)
                        .collect(),
                );
            }
        }
    }
    fn cli(&self, cmd: &str) -> CommandSpec {
        let mut c = CommandSpec::new(&self.settings.arduino_cli).args([cmd, "--no-color"]);
        if !self.settings.additional_board_urls.is_empty() {
            c = c
                .arg("--additional-urls")
                .arg(self.settings.additional_board_urls.join(","));
        }
        c
    }

    pub(crate) fn invalidate_board_options(&mut self) {
        self.bench.options = None;
    }

    fn load_board_options(&mut self, board: String, ctx: egui::Context) {
        let (tx, rx) = channel();
        let command = self
            .cli("board")
            .args(["details", "--json", "--fqbn", &board]);
        self.bench.options = Some((board, BoardOptions::Loading(rx)));
        self.handle.spawn(async move {
            let result = match run_streaming(&command, None, Default::default()).await {
                Ok(result) if result.success => {
                    serde_json::from_str::<Details>(&result.output).map_err(|err| err.to_string())
                }
                Ok(result) => Err(result.output.trim().to_owned()),
                Err(err) => Err(err.to_string()),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }

    fn board_options(&mut self, ui: &mut egui::Ui, id: &str) -> Option<String> {
        let board = base(id);
        if self
            .bench
            .options
            .as_ref()
            .is_none_or(|(current, _)| *current != board)
        {
            self.load_board_options(board.clone(), ui.ctx().clone());
        }
        let (_, state) = self.bench.options.as_mut()?;
        if let BoardOptions::Loading(rx) = state {
            match rx.try_recv() {
                Ok(Ok(details)) => *state = BoardOptions::Ready(details),
                Ok(Err(error)) => *state = BoardOptions::Failed(error),
                Err(TryRecvError::Disconnected) => {
                    *state = BoardOptions::Failed("Board options lookup stopped.".into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let mut next = None;
        match state {
            BoardOptions::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading board options…");
                });
            }
            BoardOptions::Failed(error) => {
                ui.label("Could not read board options.")
                    .on_hover_text(error.as_str());
                if text_button(ui, "Retry", ButtonKind::Secondary, true).clicked() {
                    self.load_board_options(board, ui.ctx().clone());
                }
            }
            BoardOptions::Ready(details) => {
                if details.config_options.is_empty() {
                    ui.weak("This board has no configurable options.");
                }
                for menu in &details.config_options {
                    let explicit = explicit_option(id, &menu.option);
                    let selected = menu
                        .values
                        .iter()
                        .find(|value| explicit.map_or(value.selected, |key| key == value.value));
                    let label = selected.map_or_else(
                        || explicit.unwrap_or("Default"),
                        |value| value.value_label.as_str(),
                    );
                    ui.label(&menu.option_label);
                    ui.push_id((&board, &menu.option), |ui| {
                        combo("board-option")
                            .width((ui.available_width() - SPACE_MD).max(0.0))
                            .selected_text(label)
                            .show_ui(ui, |ui| {
                                for value in &menu.values {
                                    if ui
                                        .selectable_label(
                                            selected.is_some_and(|item| item.value == value.value),
                                            &value.value_label,
                                        )
                                        .clicked()
                                    {
                                        next = Some(set(id, &menu.option, &value.value));
                                    }
                                }
                            })
                            .response
                            .on_hover_text(label);
                    });
                    ui.add_space(SPACE_XS);
                }
            }
        }
        next
    }

    pub(crate) fn board_form(&mut self, ui: &mut egui::Ui) {
        let id = self.selected_board.trim().to_owned();
        let Some(p) = self.project.clone() else {
            return;
        };
        if self.boards_loading || self.setup.is_preparing() {
            return;
        }
        ui.add_space(SPACE_SM);
        if kiln_build::catalog::core(&id).is_some()
            && !kiln_build::catalog::installed(&self.boards, &id)
        {
            self.setup_board(ui);
            return;
        }
        ui.add_enabled_ui(
            !self.busy && !self.agent_busy && !self.packages.running && !id.is_empty(),
            |ui| {
                caption(ui, "Board options");
                if id.split(':').count() > 3
                    && text_button(ui, "Restore board defaults", ButtonKind::Secondary, true)
                        .clicked()
                {
                    self.select_target(base(&id));
                    return;
                }
                let next = egui::ScrollArea::vertical()
                    .id_salt(("board-option-menus", base(&id)))
                    .max_height(136.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| self.board_options(ui, &id))
                    .inner;
                if let Some(n) = next {
                    self.select_target(n);
                    return;
                }
                ui.add_space(SPACE_SM);
                if let Some(locked) = kiln_build::arduino::locked_board(p.root()) {
                    ui.weak(format!("Pinned · {locked}"));
                    if locked != id
                        && text_button(ui, "Restore pinned target", ButtonKind::Secondary, true)
                            .clicked()
                    {
                        self.select_target(locked);
                    }
                } else if p.root().join("sketch.yaml").exists() {
                    ui.weak("Existing sketch.yaml · manage profiles in file");
                } else if text_button(ui, "Build & pin versions", ButtonKind::Secondary, true)
                    .on_hover_text(
                        "Compile and create sketch.yaml with the board core and resolved libraries",
                    )
                    .clicked()
                {
                    let mut command = self.cli("compile").args(["--dump-profile", "--fqbn", &id]);
                    command = kiln_build::arduino::with_platform_properties(command, &id);
                    self.launch(
                        Task::Pin(id.clone()),
                        command.arg(p.root().to_string_lossy()),
                    );
                }
            },
        );
        self.stop_tool(ui);
    }
    fn stop_tool(&self, ui: &mut egui::Ui) {
        if let Some((_, id, _)) = &self.bench.pending {
            ui.horizontal(|ui| {
                ui.spinner();
                if text_button(ui, "Cancel", ButtonKind::Secondary, true).clicked() {
                    let _ = self.jobs.cancel(*id);
                }
            });
        }
    }
    pub(crate) fn simulate_built(&mut self, passed: bool) {
        if !std::mem::take(&mut self.bench.simulate_next) {
            return;
        }
        if !passed {
            self.bench.output = "Build failed. See Output and Problems.".into();
            return;
        }
        let Some(registry) = self.registry.clone() else {
            return;
        };
        let (tx, rx) = channel();
        let job = self.jobs.start(JobKind::Other);
        self.bench.pending = Some((Task::Tests, job.id(), rx));
        self.busy = true;
        let expected = self.bench.expected.clone();
        let analog = self.bench.analog;
        self.bench.output = "Running up to two simulated seconds at 16 MHz…".into();
        self.handle.spawn(async move {
            let run = async {
                registry
                    .call(
                        "debug_avr",
                        serde_json::json!({"action":"start","analog0":analog}),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let mut text = String::new();
                let mut last = serde_json::Value::Null;
                for _ in 0..16 {
                    if job.is_cancelled() {
                        return Err("Simulation stopped".into());
                    }
                    last = registry
                        .call(
                            "debug_avr",
                            serde_json::json!({"action":"run","cycles":2000000}),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    text.push_str(last["serial"].as_str().unwrap_or_default());
                    if (!expected.is_empty() && text.contains(&expected)) || text.len() > 64000 {
                        break;
                    }
                }
                if !expected.is_empty() && !text.contains(&expected) {
                    return Err(format!(
                        "Expected {expected:?} in serial output. Received:\n{text}"
                    ));
                }
                let label = if expected.is_empty() {
                    "Simulation finished"
                } else {
                    "Serial assertion passed"
                };
                Ok(format!(
                    "{label} · {} cycles · outputs {}\n{text}",
                    last["cycles"], last["outputs"]
                ))
            }
            .await;
            let _ = registry
                .call("debug_avr", serde_json::json!({"action":"stop"}))
                .await;
            job.finish(
                if job.is_cancelled() {
                    JobStatus::Cancelled
                } else if run.is_ok() {
                    JobStatus::Succeeded
                } else {
                    JobStatus::Failed
                },
                None,
            );
            let _ = tx.send(run);
        });
    }
    pub(crate) fn tests_panel(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = SPACE_SM;
                self.tests_panel_body(ui);
            });
    }

    fn tests_panel_body(&mut self, ui: &mut egui::Ui) {
        use crate::components::{text_button, ButtonKind};
        use crate::panels::hint;
        let Some(p) = self.project.clone() else {
            hint(ui, "Open a project to test it.");
            return;
        };
        if p.kind() == ProjectKind::MicroPython {
            hint(
                ui,
                "Verify checks selected Python modules with host Python. Use Serial lab to check output on a MicroPython board.",
            );
            ui.add_space(SPACE_XS);
            if text_button(ui, "Check syntax", ButtonKind::Secondary, true).clicked() {
                self.run_build(false);
            }
            return;
        }
        if p.kind() == ProjectKind::Arduino {
            if kiln_build::catalog::is_esp32(&self.selected_board) {
                hint(
                    ui,
                    "ESP32 · Verify compiles without hardware. Use Serial with a connected board or Debug server with a compatible probe. The built-in simulator runs AVR only.",
                );
                ui.add_space(SPACE_XS);
                if text_button(ui, "Verify sketch", ButtonKind::Secondary, true).clicked() {
                    self.run_build(false);
                }
                return;
            }
            hint(
                ui,
                "Arduino · Verify any installed target. Simulate ATmega328P and ATmega2560 sketches without a board.",
            );
            ui.add_space(SPACE_SM);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
                if text_button(ui, "Verify sketch", ButtonKind::Secondary, true).clicked() {
                    self.run_build(false);
                }
                ui.add(
                    egui::DragValue::new(&mut self.bench.analog)
                        .range(0..=1023)
                        .prefix("A0  "),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.bench.expected)
                        .desired_width(180.)
                        .hint_text("Expected serial text (optional)"),
                );
                if text_button(
                    ui,
                    "Build & simulate",
                    ButtonKind::Primary,
                    !self.busy && !self.agent_busy && !self.packages.running,
                )
                .clicked()
                {
                    self.start_build(false, false);
                    if self.active_build.is_some() {
                        self.bench.simulate_next = true;
                        self.bench.output = "Building for simulation…".into();
                    }
                }
                self.stop_tool(ui);
            });
            ui.add_space(SPACE_XS);
            if self.busy {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(13.0));
                    hint(ui, &self.status.clone());
                });
            }
            egui::ScrollArea::both().show(ui, |ui| {
                ui.monospace(&self.bench.output);
            });
            return;
        }
        if !self.settings.platformio_allow_package_installs {
            hint(
                ui,
                "Enable PlatformIO package installs in Settings to run tests.",
            );
            return;
        }
        let env = self.selected_environment.clone();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("PlatformIO · {env}"));
            ui.add(
                egui::TextEdit::singleline(&mut self.bench.filter)
                    .desired_width(140.)
                    .hint_text("Suite filter (optional)"),
            );
            for (label, flag) in [
                ("List tests", Some("--list-tests")),
                ("Build tests", Some("--without-uploading")),
                ("Simulate AVR", Some("--without-uploading")),
                ("Run tests", None),
            ] {
                if text_button(
                    ui,
                    label,
                    ButtonKind::Secondary,
                    !self.busy && !self.agent_busy && !self.packages.running && !env.is_empty(),
                )
                .clicked()
                {
                    let mut cmd = CommandSpec::new(&self.settings.platformio)
                        .cwd(p.root())
                        .args(["test", "-e", &env]);
                    if let Some(f) = flag {
                        cmd = cmd.arg(f);
                        if f == "--without-uploading" {
                            cmd = cmd.arg("--without-testing");
                        }
                    } else if !self.studio.matches_port(&self.ports, &self.selected_port) {
                        self.error = Some(
                            "The selected port is offline or the remembered device is ambiguous. Choose a connected port before testing."
                                .into(),
                        );
                        return;
                    } else if self.selected_port.trim().is_empty() {
                        self.error =
                            Some("Choose the board port before running hardware tests.".into());
                        return;
                    } else {
                        if self.monitoring() {
                            self.error = Some("Close the serial monitor before testing.".into());
                            return;
                        }
                        cmd = cmd.args([
                            "--upload-port",
                            &self.selected_port,
                            "--test-port",
                            &self.selected_port,
                        ]);
                    }
                    if !self.bench.filter.trim().is_empty() {
                        cmd = cmd.arg("--filter").arg(self.bench.filter.trim());
                    }
                    self.bench.output = format!("{label} · {env}…");
                    let task = if label == "Simulate AVR" {
                        if !env
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
                        {
                            self.error = Some("Invalid environment name".into());
                            return;
                        }
                        let dir = p.root().join(".pio/kiln-tests");
                        cmd = cmd.env("PLATFORMIO_BUILD_DIR", dir.to_string_lossy());
                        Task::Simulate(dir.join(&env).join("firmware.elf"))
                    } else {
                        Task::Tests
                    };
                    self.launch(task, cmd);
                }
            }
            self.stop_tool(ui);
        });
        ui.weak("Simulate AVR runs the last built Unity binary. Filter to one suite for an individual result.");
        ui.weak("Hardware tests can replace firmware. Choose the device port and close its monitor first.");
        egui::ScrollArea::both().show(ui, |ui| {
            ui.monospace(&self.bench.output);
            if let Some((Task::Tests | Task::Simulate(_), id, _)) = &self.bench.pending {
                if let Some(job) = self.jobs.snapshots().into_iter().find(|j| j.id == *id) {
                    ui.monospace(job.output.join("\n"));
                }
            }
        });
    }
}
#[test]
fn options_keep_other_choices() {
    assert_eq!(set("a:b:c:x=1,y=2", "x", "3"), "a:b:c:y=2,x=3");
}
#[test]
fn pin_is_portable_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let text="profiles:\n  uno:\n    fqbn: arduino:avr:uno\n    platforms:\n      - platform: arduino:avr (1.8.6)\n    libraries:\n      - Servo (1.2.2)\n";
    let id = "arduino:avr:uno";
    pin(dir.path(), id, text).unwrap();
    assert_eq!(
        kiln_build::arduino::locked_board(dir.path()).as_deref(),
        Some(id)
    );
    assert!(pin(dir.path(), id, text).is_err());
}

fn simulate(path: &Path, job: &kiln_core::JobHandle) -> Result<String, String> {
    let data =
        std::fs::read(path).map_err(|e| format!("No test firmware at {}: {e}", path.display()))?;
    let mut cpu = kiln_sim::load(&data).map_err(|e| e.to_string())?;
    let mut count = 0;
    while cpu.cycles < 160_000_000 && cpu.sent.len() < 256 * 1024 {
        if job.is_cancelled() {
            return Err("Simulation cancelled".into());
        }
        for _ in 0..4096 {
            cpu.step()
                .map_err(|e| format!("Simulation stopped: {e:?}"))?;
        }
        if cpu.sent.len() != count {
            count = cpu.sent.len();
            if cpu.sent.ends_with(b"\n") {
                let out = String::from_utf8_lossy(&cpu.sent);
                if out.contains(" Tests ") && out.contains(" Failures ") {
                    match out.lines().last() {
                        Some("OK") if out.contains(" 0 Failures ") => return Ok(out.into_owned()),
                        Some("FAIL") => return Err(out.into_owned()),
                        _ => {}
                    }
                }
            }
        }
    }
    Err(format!(
        "{}\nNo Unity result within 160 million cycles or 256 KiB of serial output.",
        String::from_utf8_lossy(&cpu.sent)
    ))
}

#[test]
#[ignore = "requires PlatformIOBlink test firmware built in .pio/kiln-tests"]
fn example_passes_in_simulator() {
    let job = kiln_core::JobManager::new(kiln_core::EventBus::default()).start(JobKind::Other);
    let path = std::env::var_os("KILN_PIO_TEST_ELF")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            "../../examples/PlatformIOBlink/.pio/kiln-tests/uno/firmware.elf".into()
        });
    let out = simulate(&path, &job).unwrap();
    assert!(out.contains("2 Tests 0 Failures"));
}
