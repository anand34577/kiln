use crate::{
    app::{Activity, ConsoleTab, KilnApp},
    components::{action_button, text_button, ButtonKind},
    firmware::Profile,
    icons::Icon,
    lab::Lab,
    theme::{palette, SPACE_SM},
    transport::Network,
};
use egui::{RichText, Ui};
use kiln_serial::SerialPortInfo;
use serde::{Deserialize, Serialize};

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default, Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Config {
    pub commands: Vec<String>,
    pub checks: Vec<String>,
    pub names: BTreeMap<String, String>,
    pub selected: String,
    pub profiles: BTreeMap<String, Profile>,
    pub active: String,
    pub matrix: Vec<String>,
    pub wires: BTreeMap<String, BTreeMap<String, String>>,
    pub power: crate::lab::Power,
    pub keys: Vec<String>,
    pub broker: String,
    pub port: u16,
    pub tls: bool,
    pub topic: String,
    pub user: String,
    #[serde(skip)]
    pub endpoint: String,
}
#[derive(Default)]
pub struct Studio {
    pub ops: crate::operations::Operations,
    pub open: bool,
    pub page: usize,
    pub cfg: Config,
    pub path: PathBuf,
    pub scope: String,
    pub lab: Lab,
    pub net: Network,
    pub alias: String,
    pub component: String,
    pub profile_name: String,
    pub key: String,
    pub value: String,
    pub version: String,
    pub selected_bin: String,
    pub confirm: bool,
    pub notice: String,
    dirty: Option<Instant>,
}

use kiln_serial::identity::{identity, unique};
impl Studio {
    pub fn load(root: &Path, settings: &Path) -> Self {
        let scope = crate::firmware::digest(root.as_os_str().as_encoded_bytes());
        let path = settings.with_file_name(format!("devices-{scope}.json"));
        let mut notice = String::new();
        let mut cfg = Config {
            port: 8883,
            tls: true,
            topic: "kiln/#".into(),
            ..Default::default()
        };
        if path.exists() {
            match fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|s| serde_json::from_slice(&s).map_err(|e| e.to_string()))
            {
                Ok(c) => cfg = c,
                Err(e) => notice = format!("Cannot load device settings: {e}"),
            }
        }
        let mut s = Self::default();
        s.path = path;
        s.scope = scope;
        s.cfg = cfg;
        s.notice = notice;
        s.version = "1.0.0".into();
        s.profile_name = "Development".into();
        s
    }
    fn save(&mut self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let temp = self
            .path
            .with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> anyhow::Result<()> {
            fs::create_dir_all(self.path.parent().unwrap())?;
            fs::write(&temp, serde_json::to_vec_pretty(&self.cfg)?)?;
            fs::rename(&temp, &self.path)?;
            Ok(())
        })();
        if let Err(e) = result {
            self.notice = format!("Could not save device settings: {e}");
        }
        self.dirty = None;
    }
    pub fn remember_port(&mut self, ports: &[SerialPortInfo], port: &str) {
        let key = ports
            .iter()
            .find(|p| p.name == port)
            .and_then(identity)
            .filter(|s| unique(ports, s).is_some())
            .unwrap_or_default();
        self.cfg.selected = key;
        self.dirty = Some(Instant::now());
    }
    pub fn matches_port(&self, ports: &[SerialPortInfo], port: &str) -> bool {
        ports.iter().any(|p| p.name == port)
            && (self.cfg.selected.is_empty()
                || unique(ports, &self.cfg.selected).is_some_and(|p| p.name == port))
    }
    pub fn target_present(&self, ports: &[SerialPortInfo], port: &str) -> bool {
        if port.is_empty() {
            return false;
        }
        if self.cfg.selected.is_empty() {
            ports.iter().any(|p| p.name == port)
        } else {
            ports
                .iter()
                .any(|p| identity(p).as_deref() == Some(self.cfg.selected.as_str()))
        }
    }
}
impl Drop for Studio {
    fn drop(&mut self) {
        if self.dirty.is_some() {
            self.save();
        }
    }
}
pub fn heading(ui: &mut Ui, title: &str, detail: &str) {
    ui.add_space(5.);
    ui.label(RichText::new(title).size(17.).strong());
    ui.weak(detail);
}
impl KilnApp {
    pub fn match_device(&mut self) {
        if self.busy || self.monitoring() || self.agent_busy {
            return;
        }
        if let Some(p) = unique(&self.ports, &self.studio.cfg.selected) {
            if self.selected_port != p.name && !self.second.owns(&p.name) {
                self.selected_port = p.name.clone();
                self.sync_target();
                self.status = format!("Device found on {}", p.name);
            }
        }
    }
    pub fn studio_tick(&mut self, ctx: &egui::Context) {
        if self
            .studio
            .dirty
            .is_some_and(|t| t.elapsed() > Duration::from_millis(400))
        {
            self.studio.save();
        }
        if self.project.is_none() {
            return;
        }
        if self.studio.open || !self.studio.cfg.selected.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.network_tick(ctx);
        self.replay_tick(ctx);
    }
    pub fn dashboard(&mut self, ui: &mut Ui) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let before = self.studio.cfg.clone();
        let colors = palette(self.settings.theme);
        ui.spacing_mut().item_spacing = egui::vec2(9., 7.);
        egui::Frame::new().inner_margin(14).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(project.name()).size(22.).strong());
                ui.colored_label(
                    colors.secondary,
                    self.current_target()
                        .map(|t| t.id)
                        .unwrap_or_else(|_| "Choose a target".into()),
                );
            });
            ui.horizontal_wrapped(|ui| {
                for (i, label) in [
                    "Devices",
                    "Builds",
                    "Serial lab",
                    "Wiring",
                    "Power",
                    "MQTT",
                    "Releases",
                    "Secrets",
                    "ESP32",
                    "Components",
                ]
                .iter()
                .enumerate()
                {
                    if crate::components::tab(ui, label, None, self.studio.page == i).clicked() {
                        self.studio.page = i;
                        self.studio.confirm = false;
                    }
                }
            });
            ui.separator();
            if !self.studio.notice.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    if text_button(ui, "Dismiss", ButtonKind::Quiet, true).clicked() {
                        self.studio.notice.clear();
                    }
                    ui.label(&self.studio.notice);
                });
            }
            if !self.studio.ops.result.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    ui.label(RichText::new("Last operation").color(colors.text));
                    if text_button(ui, "Copy report", ButtonKind::Quiet, true).clicked() {
                        ui.ctx().copy_text(self.studio.ops.result.clone());
                    }
                    if text_button(ui, "Dismiss", ButtonKind::Quiet, true).clicked() {
                        self.studio.ops.result.clear();
                    }
                });
                ui.colored_label(
                    if self.studio.ops.passed {
                        colors.success
                    } else {
                        colors.error
                    },
                    &self.studio.ops.summary,
                );
                ui.collapsing("Report details", |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("operation_result")
                        .max_height(110.)
                        .show(ui, |ui| {
                            ui.monospace(&self.studio.ops.result);
                        });
                });
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt(("dashboard", self.studio.page))
                .show(ui, |ui| match self.studio.page {
                    0 => self.devices_ui(ui),
                    1 => self.builds_ui(ui),
                    2 => self.serial_lab(ui),
                    3 => self.wiring_ui(ui),
                    4 => self.studio.cfg.power.ui(ui),
                    5 => self.mqtt_ui(ui),
                    6 => self.releases_ui(ui),
                    7 => self.vault_ui(ui),
                    8 => self.esp_ui(ui),
                    _ => self.components_ui(ui),
                });
        });
        if self.studio.cfg != before {
            self.studio.dirty = Some(Instant::now());
        }
    }
    fn devices_ui(&mut self, ui: &mut Ui) {
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == kiln_project::ProjectKind::MicroPython)
        {
            self.python_controls(ui);
        }
        let colors = palette(self.settings.theme);
        let idle = !self.busy && !self.agent_busy && !self.packages.running;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(SPACE_SM, SPACE_SM);
            if action_button(
                ui,
                "Check setup",
                Some(Icon::Check),
                ButtonKind::Secondary,
                idle,
            )
            .clicked()
            {
                self.run_checks();
            }
            if action_button(
                ui,
                "Boards & ports",
                Some(Icon::Boards),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                self.show_activity(Activity::Boards);
                self.refresh_boards();
            }
            if action_button(
                ui,
                "Examples",
                Some(Icon::Libraries),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                self.open_examples();
            }
            if action_button(
                ui,
                "Packages",
                Some(Icon::Packages),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                self.open_packages();
            }
            if action_button(
                ui,
                "Preferences",
                Some(Icon::Settings),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                self.open_settings();
            }
            if action_button(ui, "Refresh", Some(Icon::Refresh), ButtonKind::Quiet, true).clicked()
            {
                self.refresh_ports();
            }
        });
        if !self.boards_loading
            && self
                .project
                .as_ref()
                .is_some_and(|p| p.kind() == kiln_project::ProjectKind::Arduino)
            && !kiln_build::catalog::installed(&self.boards, &self.selected_board)
        {
            self.setup_board(ui);
        }
        heading(
            ui,
            "Connected devices",
            "Select a port to use it for uploads and serial monitoring.",
        );
        if self.ports.is_empty() {
            ui.label("Connect a board with a data cable. You can still verify code and simulate AVR tests.");
        }
        for p in self.ports.clone() {
            let id = identity(&p).filter(|s| unique(&self.ports, s).is_some());
            let selected = self.selected_port == p.name;
            let name = id
                .as_ref()
                .and_then(|s| self.studio.cfg.names.get(s))
                .cloned()
                .or(p.description.clone())
                .unwrap_or_else(|| "Serial device".into());
            egui::Frame::new()
                .fill(if selected { colors.surface_active } else { colors.surface })
                .inner_margin(10)
                .corner_radius(5)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());

                    ui.horizontal_wrapped(|ui| {
                        crate::components::led(ui, colors.success);
                        ui.strong(name);
                        ui.monospace(&p.name);

                        if self.second.owns(&p.name) {
                            ui.label("Second board");
                        } else if selected && self.studio.matches_port(&self.ports, &p.name) {
                            ui.label(if self.monitoring() { "Monitoring" } else { "Selected" });
                        } else if text_button(ui, "Select", ButtonKind::Secondary, idle && !self.monitoring())
                            .clicked()
                        {
                            self.select_port(p.name.clone());
                        }
                    });

                    if selected {
                        if let Some(key) = id {
                            ui.horizontal_wrapped(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.studio.alias).desired_width(150.).hint_text("Device nickname"));

                                if text_button(ui, "Remember", ButtonKind::Secondary, true)
                                    .clicked()
                                {
                                    self.studio.cfg.selected = key.clone();
                                    let alias = std::mem::take(&mut self.studio.alias);
                                    self.studio.cfg.names.insert(key.clone(), if alias.trim().is_empty() { p.name.clone() } else { alias });
                                }
                                ui.weak(key);
                            });
                        } else {
                            ui.weak("No unique USB serial number. Select this port manually after reconnecting.");
                        }
                    }
                });
        }
        for (key, name) in self.studio.cfg.names.clone() {
            ui.horizontal_wrapped(|ui| {
                if let Some(p) = unique(&self.ports, &key) {
                    ui.weak(format!("{name} · {}", p.name));
                } else {
                    ui.weak(format!("{name} · Offline or ambiguous"));
                }
                if text_button(ui, "Forget", ButtonKind::Quiet, true).clicked() {
                    self.studio.cfg.names.remove(&key);
                    if key == self.studio.cfg.selected {
                        self.studio.cfg.selected.clear();
                    }
                }
            });
        }
        ui.separator();
        heading(
            ui,
            "Firmware",
            "Verify the current target or open Builds to check a set of boards.",
        );
        ui.horizontal_wrapped(|ui| {
            if crate::components::action_button(ui, "Verify", None, ButtonKind::Primary, idle)
                .clicked()
            {
                self.run_build(false);
            }
            if ui
                .add_enabled(idle, egui::Button::new("Rebuild"))
                .on_hover_text("Compile again even though nothing changed (Ctrl+Shift+R)")
                .clicked()
            {
                self.run_rebuild();
            }
            if ui
                .add_enabled(
                    idle && !self.selected_port.is_empty(),
                    egui::Button::new("Upload"),
                )
                .clicked()
            {
                self.run_build(true);
            }
            for (label, tab) in [
                ("Monitor", ConsoleTab::Serial),
                ("Tests", ConsoleTab::Tests),
                ("History", ConsoleTab::History),
            ] {
                if text_button(ui, label, ButtonKind::Secondary, true).clicked() {
                    self.open_dock(tab);
                }
            }
        });
        ui.add_space(6.);
        if ui.available_width() > 660. {
            ui.columns(2, |cols| {
                self.budget_ui(&mut cols[0]);
                self.health_ui(&mut cols[1]);
            });
        } else {
            self.budget_ui(ui);
            self.health_ui(ui);
        }
        ui.separator();
        ui.weak(&self.status);
        ui.separator();
        heading(
            ui,
            "Ask the assistant",
            "Choose a task, then review and send the prompt.",
        );
        self.agent_starters(ui);
    }
    fn health_ui(&self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let dep = match self.project.as_ref() {
            Some(p) if p.kind() == kiln_project::ProjectKind::PlatformIo => "platformio.ini",
            Some(p) if kiln_build::arduino::locked_board(p.root()).is_some() => {
                "Pinned in sketch.yaml"
            }
            Some(p) if p.root().join("sketch.yaml").exists() => "Custom sketch.yaml",
            _ => "Unpinned · see Boards",
        };
        let test = self
            .bench
            .output
            .lines()
            .rev()
            .find(|l| l.contains(" Tests ") || l.contains("test cases:"))
            .or_else(|| self.bench.output.lines().next())
            .unwrap_or("No test results yet");
        let profile = if self.builds.profile.is_empty() {
            "Current settings"
        } else {
            self.builds.profile.as_str()
        };
        egui::Grid::new("health").spacing([20., 8.]).show(ui, |ui| {
            for (label, value) in [
                ("Profile", profile.to_owned()),
                ("Dependencies", dep.to_owned()),
                ("Board pins", self.insight.pin_summary()),
                ("Last test task", test.chars().take(60).collect()),
            ] {
                ui.colored_label(colors.text_secondary, label);
                ui.label(value);
                ui.end_row();
            }
        });
    }
}
#[test]
fn usb_match_is_unique() {
    let make = |n: &str| SerialPortInfo {
        name: n.into(),
        vid: Some(1),
        pid: Some(2),
        serial_number: Some("device".into()),
        description: None,
    };
    let key = identity(&make("COM1")).unwrap();
    assert_eq!(unique(&[make("COM8")], &key).unwrap().name, "COM8");
    assert!(unique(&[make("COM8"), make("COM9")], &key).is_none());
}

#[test]
fn manual_port_must_still_be_present() {
    let port = SerialPortInfo {
        name: "COM20".into(),
        vid: None,
        pid: None,
        serial_number: None,
        description: None,
    };
    let studio = Studio::default();
    assert!(studio.matches_port(std::slice::from_ref(&port), "COM20"));
    assert!(!studio.matches_port(&[], "COM20"));
}

#[test]
fn remembered_port_follows_only_a_unique_usb_identity() {
    let make = |name: &str| SerialPortInfo {
        name: name.into(),
        vid: Some(0x303a),
        pid: Some(0x1001),
        serial_number: Some("board".into()),
        description: None,
    };
    let mut studio = Studio::default();
    studio.cfg.selected = identity(&make("COM20")).unwrap();
    assert!(studio.matches_port(&[make("COM21")], "COM21"));
    assert!(!studio.matches_port(&[make("COM21")], "COM20"));
    assert!(!studio.matches_port(&[make("COM21"), make("COM22")], "COM21"));
}

#[test]
fn target_presence_tracks_identity_across_port_changes() {
    let make = |name: &str| SerialPortInfo {
        name: name.into(),
        vid: Some(0x303a),
        pid: Some(0x1001),
        serial_number: Some("board".into()),
        description: None,
    };
    let mut studio = Studio::default();
    studio.cfg.selected = identity(&make("COM20")).unwrap();
    assert!(!studio.target_present(&[], "COM20"));
    assert!(studio.target_present(&[make("COM21")], "COM20"));
    assert!(studio.target_present(&[make("COM21"), make("COM22")], "COM20"));
}

#[test]
fn local_settings_survive_without_serializing_secrets() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("config.toml");
    let mut s = Studio::load(root.path(), &file);
    s.cfg.names.insert("usb".into(), "Gateway".into());
    s.cfg.matrix.push("arduino:avr:uno".into());
    s.cfg.endpoint = "https://localhost/private".into();
    s.value = "password-never-save".into();
    s.save();
    let text = fs::read_to_string(&s.path).unwrap();
    assert!(!text.contains("password-never-save") && !text.contains("private"));
    let loaded = Studio::load(root.path(), &file);
    assert_eq!(loaded.cfg.names["usb"], "Gateway");
    assert_eq!(loaded.cfg.matrix, s.cfg.matrix);
}
