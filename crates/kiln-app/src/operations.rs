//! Desktop actions for reviewed hardware calls. Keep all device I/O off the UI thread.
use crate::{
    app::{AppMessage, KilnApp},
    components::{field, text_button, ButtonKind},
    studio::heading,
};
use egui::Ui;
use serde_json::{json, Value};

#[derive(Default)]
pub struct Operations {
    pub release: String,
    pub pattern: String,
    pub search: String,
    pub partition: String,
    pico_drive: Option<std::path::PathBuf>,
    python_plan: Option<Value>,
    inspected: Option<(String, Value)>,
    pub result: String,
    pub summary: String,
    pub passed: bool,
}

impl KilnApp {
    pub(crate) fn bench_idle(&self) -> bool {
        !self.busy && !self.agent_busy && !self.packages.running && self.assistant.paused.is_none()
    }

    pub(crate) fn bench_call(&mut self, name: &'static str, args: Value) {
        if !self.bench_idle() {
            return;
        }
        let Some(registry) = self.registry.clone() else {
            return;
        };
        self.sync_target();
        let sender = self.message_tx.clone();
        self.busy = true;
        self.status = if name == "micropython_plan" {
            "Reading Python modules…".into()
        } else {
            format!("Running {}", name.replace('_', " "))
        };
        self.studio.ops.result.clear();
        self.handle.spawn(async move {
            // Each write comes from a dedicated, user-initiated button with visible arguments.
            let result = match name {
                "restore_release" => registry.call_approved(name, args.clone()).await,
                _ => registry.call(name, args.clone()).await,
            };
            let _ = sender.send(AppMessage::Operation(
                name,
                args,
                result.map_err(|e| e.to_string()),
            ));
        });
    }

    pub(crate) fn bench_done(&mut self, name: &str, args: Value, result: Result<Value, String>) {
        self.busy = false;
        let ok = result.as_ref().is_ok_and(|v| v["success"] != false);
        self.status = format!(
            "{} · {}",
            name.replace('_', " "),
            if ok { "Complete" } else { "Failed" }
        );
        if name == "micropython_plan" {
            self.studio.ops.python_plan = result.as_ref().ok().cloned();
            if ok {
                self.studio.ops.passed = true;
                self.studio.ops.result.clear();
                self.status = "MicroPython files ready for review".into();
                return;
            }
        }
        if name == "inspect_release" {
            self.studio.ops.inspected = result
                .as_ref()
                .ok()
                .map(|v| (args["path"].as_str().unwrap_or_default().into(), v.clone()));
        }
        self.studio.ops.passed = ok;
        self.studio.ops.summary = match &result {
            Err(e) => e.clone(),
            Ok(v) => match name {
                "serial_suite" => format!(
                    "{} of {} messages matched · {}",
                    v["completed"],
                    v["total"],
                    v["reason"].as_str().unwrap_or_default()
                ),
                "esp_report" => format!(
                    "{} · {} partition entries · {}",
                    v["reset"].as_str().unwrap_or("No reset line found"),
                    v["partitions"].as_array().map_or(0, Vec::len),
                    if v["crash"].is_null() {
                        "No panic found"
                    } else {
                        "Panic detected"
                    }
                ),
                "pico_copy" => "UF2 copied. Check the rebooted board in Serial. No device readback was performed.".into(),
                "inspect_release" => format!(
                    "Checksums match · {}",
                    v["target"].as_str().unwrap_or_default()
                ),
                "restore_release" if ok => {
                    if let Some(error) = v["monitor_error"].as_str() {
                        format!("Firmware restored. Reopen Serial. {error}")
                    } else {
                        "Firmware restored. Check device output in Serial.".into()
                    }
                }
                _ => self.status.clone(),
            },
        };
        self.studio.ops.result = match result {
            Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_default(),
            Err(e) => e,
        };
        if !ok {
            self.error = Some(self.studio.ops.summary.clone());
        }
    }

    /// Pick a release folder. It has to be in the project, where the tools that
    /// check it can read it.
    fn choose_release(&mut self) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return;
        };
        let kept = root.join(".kiln");
        let start = if kept.is_dir() { &kept } else { &root };
        let Some(folder) = rfd::FileDialog::new().set_directory(start).pick_folder() else {
            return;
        };
        let folder = dunce::canonicalize(&folder).unwrap_or(folder);
        match folder.strip_prefix(&root) {
            Ok(inside) => self.studio.ops.release = crate::views::slashed(inside),
            Err(_) => {
                self.error = Some("Choose a release folder inside this project.".into());
            }
        }
    }

    pub(crate) fn recovery_ui(&mut self, ui: &mut Ui) {
        heading(ui,"Restore archived firmware","Choose a trusted release folder in this project. Restore Arduino AVR, standard ESP32 or supported PlatformIO firmware. Original Pico UF2 uses BOOTSEL.");
        let idle = self.bench_idle();
        ui.horizontal_wrapped(|ui| {
            let input = field(ui, &mut self.studio.ops.release, "firmware-1.0.0", 210.0);
            crate::components::name(ui, &input, "Release folder");
            if text_button(ui, "Browse…", ButtonKind::Secondary, true).clicked() {
                self.choose_release();
            }
            if text_button(
                ui,
                "Inspect release",
                ButtonKind::Secondary,
                idle && !self.studio.ops.release.is_empty(),
            )
            .clicked()
            {
                self.studio.ops.pico_drive = None;
                self.studio.ops.inspected = None;
                self.bench_call("inspect_release", json!({"path":self.studio.ops.release}));
            }
        });
        let Some((path, info)) = self
            .studio
            .ops
            .inspected
            .clone()
            .filter(|(p, _)| p == &self.studio.ops.release)
        else {
            return;
        };
        if info["signature_verified"] == true {
            ui.label("Trusted firmware signature verified");
        } else {
            ui.label("Checksum verified. Signer identity has not been verified.");
        }
        let board = info["target"].as_str().unwrap_or_default();
        ui.monospace(format!("{} · {} bytes", board, info["bytes"]));
        if info["inspection_only"] == true {
            ui.strong(format!(
                "UF2  /  {} blocks  /  family {}",
                info["uf2"]["blocks"],
                info["uf2"]["family"].as_str().unwrap_or_default()
            ));
            if board == "rp2040:rp2040:rpipico"
                && info["uf2"]["pico_layout"] == true
                && self.current_target().is_ok_and(|t| t.id == board)
            {
                ui.label("Original Pico only. Back up data, disconnect other boards and select the RPI-RP2 volume in BOOTSEL mode. This volume cannot identify an individual board.");
                if text_button(ui, "Choose BOOTSEL drive…", ButtonKind::Secondary, idle).clicked()
                {
                    self.studio.ops.pico_drive = rfd::FileDialog::new().pick_folder();
                }
                if let Some(drive) = self.studio.ops.pico_drive.clone() {
                    ui.monospace(drive.display().to_string());
                    if text_button(
                        ui,
                        "Replace Pico firmware on this drive",
                        ButtonKind::Secondary,
                        idle,
                    )
                    .clicked()
                    {
                        if let Some(registry) = self.registry.clone() {
                            self.sync_target();
                            self.busy = true;
                            self.status = "Copying Pico firmware…".into();
                            self.studio.ops.inspected = None;
                            self.studio.ops.pico_drive = None;
                            let digest = info["sha256"].as_str().unwrap_or_default().to_owned();
                            let tx = self.message_tx.clone();
                            self.handle.spawn(async move {
                                let result = registry
                                    .copy_pico(&path, &digest, &drive)
                                    .await
                                    .map_err(|e| e.to_string());
                                let _ =
                                    tx.send(AppMessage::Operation("pico_copy", json!({}), result));
                            });
                        }
                    }
                }
            } else {
                ui.label("Inspection only. Desktop copying requires the original Pico target and a matching 2 MB RP2040 layout.");
            }
            ui.label(format!(
                "SHA-256  {}",
                info["sha256"].as_str().unwrap_or_default()
            ));
            return;
        }
        let pio = info["platformio"].is_object();
        if pio {
            ui.label(format!(
                "{}  /  {}",
                info["platformio"]["board"].as_str().unwrap_or_default(),
                info["platformio"]["platform"].as_str().unwrap_or_default()
            ));
            if let Some(files) = info["files"].as_object() {
                ui.monospace(files.keys().cloned().collect::<Vec<_>>().join(", "));
            }
            if info["platformio"]["board"] == "esp32-c3-devkitm-1" {
                ui.strong("Replaces bootloader, partition table, OTA selection and application. Back up data and confirm the default 4 MB layout.");
            }
            if info["platformio"]["board"] == "blackpill_f103c8" {
                ui.strong("Requires the STM32 serial bootloader and a dedicated USB serial adapter. Confirm boot mode first.");
            }
            ui.weak("PlatformIO uploads archived files without compiling sources. Verification depends on the uploader.");
        }
        if board.starts_with("esp32:") {
            ui.label("This will replace the bootloader, partition table and application. Confirm the flash layout and back up device data first.");
        }
        ui.label(format!(
            "SHA-256  {}",
            info["sha256"].as_str().unwrap_or_default()
        ));
        if !self.current_target().is_ok_and(|t| t.id == board) {
            ui.label("Select the exact release board in Boards before restoring.");
            return;
        }
        let Some(id) = self
            .ports
            .iter()
            .find(|p| p.name == self.selected_port)
            .and_then(kiln_serial::identity::identity)
            .filter(|k| {
                kiln_serial::identity::unique(&self.ports, k).is_some()
                    && self.studio.matches_port(&self.ports, &self.selected_port)
            })
        else {
            ui.label("Select a device with a unique USB serial number to enable recovery.");
            return;
        };
        ui.label(format!("{} · {}", self.selected_port, id));
        if text_button(
            ui,
            if pio {
                "Replace archived firmware on device"
            } else {
                "Replace firmware and verify"
            },
            ButtonKind::Secondary,
            idle,
        )
        .clicked()
        {
            self.studio.ops.inspected = None;
            self.bench_call("restore_release",json!({"path":path,(if pio{"environment"}else{"fqbn"}):board,"sha256":info["sha256"],"usb_id":id,"port":self.selected_port}));
        }
    }
}

impl KilnApp {
    pub(crate) fn serial_automation(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "Serial checks",
            "Add expected messages in order. A run reads the open monitor for up to five seconds.",
        );
        ui.horizontal_wrapped(|ui| {
            field(
                ui,
                &mut self.studio.ops.pattern,
                "Expected text, e.g. led:1",
                190.0,
            );
            let add = (1..=256).contains(&self.studio.ops.pattern.len())
                && self.studio.cfg.checks.len() < 32;
            if text_button(ui, "Add check", ButtonKind::Secondary, add).clicked() {
                self.studio
                    .cfg
                    .checks
                    .push(std::mem::take(&mut self.studio.ops.pattern));
            }
            if text_button(
                ui,
                "Run on monitor",
                ButtonKind::Secondary,
                self.bench_idle() && self.monitoring() && !self.studio.cfg.checks.is_empty(),
            )
            .clicked()
            {
                self.bench_call(
                    "serial_suite",
                    json!({"port":self.selected_port,"expect":self.studio.cfg.checks}),
                );
            }
            if !self.monitoring()
                && text_button(ui, "Open monitor", ButtonKind::Secondary, self.bench_idle())
                    .clicked()
            {
                self.toggle_serial();
            }
        });
        let mut remove = None;
        for (i, text) in self.studio.cfg.checks.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(format!("{}  {}", i + 1, text));
                if text_button(ui, "Remove", ButtonKind::Quiet, true).clicked() {
                    remove = Some(i);
                }
            });
        }
        if let Some(i) = remove {
            self.studio.cfg.checks.remove(i);
        }
        heading(
            ui,
            "Saved commands",
            "Stored locally in plain text. Load a command to review it in Serial before sending.",
        );
        ui.horizontal_wrapped(|ui| {
            field(ui, &mut self.serial_input, "Command", 200.0);
            if text_button(
                ui,
                "Save command",
                ButtonKind::Secondary,
                (1..=1024).contains(&self.serial_input.len())
                    && self.studio.cfg.commands.len() < 32
                    && !self.studio.cfg.commands.contains(&self.serial_input),
            )
            .clicked()
            {
                self.studio.cfg.commands.push(self.serial_input.clone());
            }
        });
        let mut forget = None;
        for (i, text) in self.studio.cfg.commands.clone().into_iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                if text_button(ui, "Load in Serial", ButtonKind::Quiet, true).clicked() {
                    self.serial_input = text.clone();
                    self.open_dock(crate::app::ConsoleTab::Serial);
                }
                if text_button(ui, "Forget", ButtonKind::Quiet, true).clicked() {
                    forget = Some(i);
                }
                ui.monospace(text);
            });
        }
        if let Some(i) = forget {
            self.studio.cfg.commands.remove(i);
        }
        ui.separator();
    }

    pub(crate) fn esp_ui(&mut self, ui: &mut Ui) {
        heading(ui,"ESP32 diagnostics","Inspect project partitions and the latest monitor reset or panic. Empty offsets are assigned by the build tools.");
        ui.horizontal_wrapped(|ui|{
            field(ui, &mut self.studio.ops.partition, "partitions.csv", 200.0);
            if text_button(ui, "Inspect ESP32", ButtonKind::Secondary, self.bench_idle()).clicked(){
                let text=self.serial.text();
                let mut args=json!({"serial":&text[text.ceil_char_boundary(text.len().saturating_sub(65536))..]});
                if !self.studio.ops.partition.is_empty(){args["path"]=json!(self.studio.ops.partition);}
                self.bench_call("esp_report",args);
            }
        });
    }
}

impl KilnApp {
    pub(crate) fn components_ui(&mut self, ui: &mut Ui) {
        use kiln_insight::templates::{components, EXAMPLES};
        heading(ui,"Components","Find an example by part, signal or library. Check voltage, power and pin assignments against your hardware before wiring.");
        field(
            ui,
            &mut self.studio.ops.search,
            "Search components",
            f32::INFINITY,
        );
        let mut found = false;
        for item in components(&self.studio.ops.search) {
            found = true;
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.strong(item.name);
                ui.weak(item.library);
                if text_button(
                    ui,
                    &format!("Create {}", item.template),
                    ButtonKind::Secondary,
                    self.bench_idle(),
                )
                .clicked()
                {
                    if let Some(&(name, _, code)) = EXAMPLES.iter().find(|e| e.0 == item.template) {
                        if let Err(e) = self.new_starter(name, code) {
                            self.error = Some(e.to_string());
                        }
                    }
                }
            });
            ui.label(item.signals);
        }
        if !found {
            ui.label("No matching parts. Try LCD, A0 or I2C.");
        }
    }

    pub(crate) fn review_python(&mut self) {
        if !self.bench_idle() {
            return;
        }
        if !self.save_first() {
            return;
        }
        self.studio.open = true;
        self.studio.page = 0;
        self.studio.ops.python_plan = None;
        self.bench_call("micropython_plan", json!({}));
    }

    pub(crate) fn python_controls(&mut self, ui: &mut Ui) {
        heading(
            ui,
            "MicroPython",
            "Review saves your edits. Back up the board before replacing files with mpremote.",
        );
        ui.horizontal_wrapped(|ui| {
            if text_button(ui, "Check syntax", ButtonKind::Secondary, self.bench_idle()).clicked() {
                self.run_build(false);
            }
            if text_button(ui, "Review files", ButtonKind::Secondary, self.bench_idle()).clicked() {
                self.review_python();
            }
            if text_button(ui, "Open REPL", ButtonKind::Secondary, self.bench_idle()).clicked() {
                if !self.monitoring() {
                    self.baud_rate = 115200;
                    self.toggle_serial();
                }
                self.open_dock(crate::app::ConsoleTab::Serial);
            }
            for (label, byte) in [("Interrupt · Ctrl+C", 3), ("Soft reset · Ctrl+D", 4)] {
                if text_button(
                    ui,
                    label,
                    ButtonKind::Secondary,
                    self.monitoring() && self.bench_idle(),
                )
                .clicked()
                {
                    if let Some(port) = self.arbiter.service().session(&self.selected_port) {
                        if let Err(e) = port.write(vec![byte]) {
                            self.error = Some(e.to_string());
                        }
                    }
                }
            }
        });
        if let Some(plan) = self.studio.ops.python_plan.clone() {
            if let Some(files) = plan["files"].as_array() {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!(
                        "{} {} to replace · {} bytes",
                        files.len(),
                        if files.len() == 1 { "file" } else { "files" },
                        plan["bytes"]
                    ));
                    if ui
                        .small_button("Copy plan")
                        .on_hover_text("Copy paths, sizes and SHA-256 checksums as JSON")
                        .clicked()
                    {
                        ui.ctx().copy_text(plan.to_string());
                        self.status = "Deployment plan copied".into();
                    }
                    if text_button(ui, "Cancel review", ButtonKind::Quiet, true).clicked() {
                        self.studio.ops.python_plan = None;
                    }
                });
                egui::ScrollArea::vertical()
                    .id_salt("python-files")
                    .max_height(160.)
                    .show(ui, |ui| {
                        for f in files {
                            let name = f["path"].as_str().unwrap_or_default();
                            ui.horizontal_wrapped(|ui| {
                                ui.add_sized(
                                    [85., 18.],
                                    egui::Label::new(
                                        egui::RichText::new(format!("{} B", f["bytes"]))
                                            .monospace(),
                                    ),
                                );
                                ui.monospace(name)
                                    .on_hover_text(f["sha256"].as_str().unwrap_or_default());
                                if name == "boot.py" {
                                    ui.strong("Runs at boot");
                                }
                            });
                        }
                    });
                ui.label(
                    "Kiln verifies each file and replaces main.py last. Reset only after success.",
                );
                if self.selected_port.is_empty() {
                    ui.label("Select a port to deploy.");
                } else if text_button(ui, &format!("Deploy to {}", self.selected_port), ButtonKind::Secondary, self.bench_idle() && self.ports.iter().any(|p|p.name==self.selected_port) && self.studio.matches_port(&self.ports,&self.selected_port))
                    .on_disabled_hover_text("Check the selected port and remembered identity, then wait for any active task to finish.")
                    .clicked()
                {
                    self.studio.ops.python_plan = None;
                    self.start_reviewed_build(
                        true,
                        false,
                        plan["sha256"].as_str().map(str::to_owned),
                    );
                    if self.active_build.is_some() {
                        self.open_dock(crate::app::ConsoleTab::Output);
                    }
                }
            }
        } else {
            ui.weak("Includes root Python files except boot.py, plus lib/. Set an explicit list in kiln-micropython.json.");
        }
        if self.monitoring() {
            ui.weak("Interrupt the running script to see the prompt. Send one line at a time in Serial with CR or CRLF.");
        }
        ui.separator();
    }
}
