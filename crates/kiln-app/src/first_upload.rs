//! A guide from a board in a box to a sketch that runs on it: connect, choose
//! the board, upload, look at Serial. It uses the same actions as the rest of
//! the window and only puts them in order.

use egui::{Label, RichText, Ui};
use kiln_project::ProjectKind;
use kiln_serial::SerialPortInfo;

use crate::{
    app::{AppMessage, ConsoleTab, KilnApp},
    components::{app_palette, combo, text_button, ButtonKind},
    dialogs::dialog,
    icons::{self, Icon},
    panels::hint,
    theme::{semibold, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY},
    views::board_label,
};

#[derive(Default)]
pub(crate) struct FirstUpload {
    pub open: bool,
    /// How the last upload started here ended.
    pub outcome: Option<Result<(), String>>,
    /// USB devices Windows has no driver for, once looked for.
    pub missing: Option<Vec<Driver>>,
    looking: bool,
    all_ports: bool,
    uploading: bool,
}

/// A USB serial chip and where its maker offers the driver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Driver {
    pub chip: &'static str,
    pub page: &'static str,
}

fn driver(vid: u16, pid: u16) -> Option<Driver> {
    let (chip, page) = match (vid, pid) {
        (0x1a86, 0x5523 | 0x7522 | 0x7523) => (
            "CH340",
            "https://www.wch-ic.com/downloads/CH341SER_EXE.html",
        ),
        (0x1a86, _) => (
            "CH343 or CH910x",
            "https://www.wch-ic.com/downloads/CH343SER_EXE.html",
        ),
        (0x10c4, _) => (
            "CP210x",
            "https://www.silabs.com/developers/usb-to-uart-bridge-vcp-drivers",
        ),
        (0x0403, _) => ("FTDI", "https://ftdichip.com/drivers/vcp-drivers/"),
        (0x067b, _) => (
            "PL2303",
            "https://www.prolific.com.tw/en/portfolio-item/pl2303gs/",
        ),
        _ => return None,
    };
    Some(Driver { chip, page })
}

/// The board behind a USB identity. Chips such as CH340 sit on many boards, so
/// they name none.
fn recognise(port: &SerialPortInfo) -> Option<&'static str> {
    Some(match (port.vid?, port.pid?) {
        (0x2341 | 0x2a03, 0x0001 | 0x0043) | (0x2341, 0x0243) => "arduino:avr:uno",
        (0x2341 | 0x2a03, 0x0010 | 0x0042) | (0x2341, 0x0242) => "arduino:avr:mega",
        (0x2341 | 0x2a03, 0x0036 | 0x8036) => "arduino:avr:leonardo",
        (0x2341 | 0x2a03, 0x0037 | 0x8037) => "arduino:avr:micro",
        _ => return None,
    })
}

fn usb(port: &SerialPortInfo) -> bool {
    port.vid.is_some()
}

/// The chips in a list of Windows device names such as `USB\VID_1A86&PID_7523\5&1`.
fn drivers_in(devices: &str) -> Vec<Driver> {
    let number = |line: &str, key: &str| {
        let at = line.find(key)? + key.len();
        u16::from_str_radix(line.get(at..at + 4)?, 16).ok()
    };
    let mut found = Vec::new();
    for line in devices.lines() {
        let line = line.to_ascii_uppercase();
        let ids = number(&line, "VID_").zip(number(&line, "PID_"));
        if let Some(driver) = ids.and_then(|(vid, pid)| driver(vid, pid)) {
            if !found.contains(&driver) {
                found.push(driver);
            }
        }
    }
    found
}

/// Ask Windows for USB devices that do not work. Elsewhere the drivers are
/// part of the system.
fn missing_drivers() -> Vec<Driver> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let answer = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(
                "Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode<>0' | \
                 ForEach-Object { $_.DeviceID }",
            )
            .stdin(std::process::Stdio::null())
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .output();
        answer.map_or_else(
            |_| Vec::new(),
            |answer| drivers_in(&String::from_utf8_lossy(&answer.stdout)),
        )
    }
    #[cfg(not(windows))]
    {
        drivers_in("")
    }
}

/// The speed a sketch talks at: the number in its first `Serial.begin(…)`.
fn baud_in(source: &str) -> Option<u32> {
    source.lines().find_map(|line| {
        let code = line.split("//").next()?;
        let rest = code.split_once("Serial.begin(")?.1;
        rest.split([')', ',']).next()?.trim().parse().ok()
    })
}

impl KilnApp {
    pub(crate) fn open_first_upload(&mut self) {
        let sketch = self.project.as_ref().map(kiln_project::Project::kind);
        match sketch {
            None => self.error = Some("Open or create a sketch first.".into()),
            Some(ProjectKind::MicroPython) => self.review_python(),
            Some(_) => {
                self.first_upload = FirstUpload {
                    open: true,
                    uploading: self.first_upload.uploading,
                    ..Default::default()
                };
                self.refresh_ports();
                self.look_for_drivers();
            }
        }
    }

    fn look_for_drivers(&mut self) {
        if self.first_upload.looking {
            return;
        }
        self.first_upload.looking = true;
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let _ = sender.send(AppMessage::Drivers(missing_drivers()));
        });
    }

    pub(crate) fn drivers_found(&mut self, drivers: Vec<Driver>) {
        self.first_upload.looking = false;
        self.first_upload.missing = Some(drivers);
    }

    /// An upload ended. The guide says so when it started it.
    pub(crate) fn first_upload_ended(&mut self, passed: bool) {
        if std::mem::take(&mut self.first_upload.uploading) {
            self.first_upload.outcome = Some(if passed {
                Ok(())
            } else {
                Err(self.error.clone().unwrap_or_else(|| self.status.clone()))
            });
        }
    }

    fn sketch_baud(&self) -> Option<u32> {
        baud_in(&self.editor_text).or_else(|| {
            self.insight
                .sources()
                .iter()
                .find_map(|file| baud_in(&file.text))
        })
    }

    pub(crate) fn show_first_upload(&mut self, ui: &mut Ui) {
        let height = (ui.ctx().content_rect().height() - 200.0).max(200.0);
        let closed = dialog(
            ui,
            "first-upload",
            "First upload",
            540.0,
            self,
            |ui, app| {
                egui::ScrollArea::vertical()
                    .max_height(height)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = SPACE_XS;
                        app.connect_step(ui);
                        app.board_step(ui);
                        app.upload_step(ui);
                        app.result_step(ui);
                    });
            },
            |ui, app| {
                if text_button(ui, "Close", ButtonKind::Secondary, true).clicked() {
                    app.first_upload.open = false;
                }
            },
        );
        if closed {
            self.first_upload.open = false;
        }
    }

    fn connected(&self) -> bool {
        !self.selected_port.is_empty() && self.studio.matches_port(&self.ports, &self.selected_port)
    }

    fn board_ready(&self) -> bool {
        let arduino = self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == ProjectKind::Arduino);
        if arduino {
            kiln_build::catalog::installed(&self.boards, &self.selected_board)
        } else {
            self.current_target().is_ok()
        }
    }

    fn connect_step(&mut self, ui: &mut Ui) {
        let done = self.connected();
        step(ui, 1, "Connect the board", done, |ui| {
            let ports = self.ports.clone();
            let shown: Vec<_> = ports
                .iter()
                .filter(|port| {
                    usb(port) || self.first_upload.all_ports || port.name == self.selected_port
                })
                .collect();
            if !shown.iter().any(|port| usb(port)) {
                self.no_board(ui);
            }
            let mut chosen = None;
            for port in shown {
                let known = recognise(port);
                let what = known
                    .map(|id| board_label(&self.boards, id))
                    .or_else(|| port.description.clone())
                    .unwrap_or_else(|| "Serial port".into());
                ui.horizontal(|ui| {
                    if port.name == self.selected_port {
                        ui.label(format!("{what} on {} is selected.", port.name));
                    } else {
                        ui.label(format!("{what} on {}", port.name));
                        let idle = !self.busy && !self.monitoring();
                        let label = format!("Use {}", port.name);
                        if text_button(ui, &label, ButtonKind::Secondary, idle).clicked() {
                            chosen = Some((port.name.clone(), known));
                        }
                    }
                });
            }
            if let Some((port, known)) = chosen {
                self.select_port(port);
                let arduino = self
                    .project
                    .as_ref()
                    .is_some_and(|p| p.kind() == ProjectKind::Arduino);
                if let Some(board) = known.filter(|_| arduino) {
                    self.select_target(board.into());
                }
            }
            let others = ports.iter().filter(|port| !usb(port)).count();
            if others > 0 && !self.first_upload.all_ports {
                let label = format!("Show other ports ({others})");
                if text_button(ui, &label, ButtonKind::Quiet, true).clicked() {
                    self.first_upload.all_ports = true;
                }
            }
        });
    }

    fn no_board(&mut self, ui: &mut Ui) {
        ui.label("No USB board was found yet. Plug it in now; it appears here by itself.");
        match self.first_upload.missing.clone() {
            Some(drivers) if !drivers.is_empty() => {
                for driver in drivers {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "Windows sees a board with a {} chip but has no driver for it.",
                            driver.chip
                        ));
                        ui.hyperlink_to(format!("Get the {} driver", driver.chip), driver.page);
                    });
                }
            }
            _ if cfg!(target_os = "linux") => hint(
                ui,
                "Still nothing? Try another cable: many only carry power. Your user may also need to be in the dialout group.",
            ),
            _ => hint(
                ui,
                "Still nothing? Try another USB cable or socket: many cables only carry power.",
            ),
        }
        let ready = !self.first_upload.looking;
        if text_button(ui, "Look again", ButtonKind::Secondary, ready).clicked() {
            self.refresh_ports();
            self.look_for_drivers();
        }
    }

    fn board_step(&mut self, ui: &mut Ui) {
        let arduino = self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == ProjectKind::Arduino);
        step(ui, 2, "Choose the board", self.board_ready(), |ui| {
            if !arduino {
                let name = self.selected_environment.clone();
                ui.label(if name.is_empty() {
                    "The environment in platformio.ini is used.".to_owned()
                } else {
                    format!("Environment {name}")
                });
                return;
            }
            let current = board_label(&self.boards, &self.selected_board);
            let mut wanted = None;
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled_ui(!self.busy, |ui| {
                    combo("first-upload-board", "Board")
                        .width(260.0)
                        .selected_text(current)
                        .show_ui(ui, |ui| {
                            let own = kiln_build::catalog::base(&self.selected_board);
                            for (board, _) in kiln_build::catalog::choices(&self.boards) {
                                if ui.selectable_label(board.id == own, &board.name).clicked() {
                                    wanted = Some(board.id.clone());
                                }
                            }
                        });
                });
                if self.boards_loading {
                    ui.label("Reading the installed boards…");
                } else if !self.board_ready()
                    && text_button(ui, "Install support", ButtonKind::Secondary, !self.busy)
                        .clicked()
                {
                    self.install_board_support();
                }
            });
            let selected = self.ports.iter().find(|p| p.name == self.selected_port);
            if selected.is_some_and(|port| usb(port) && recognise(port).is_none()) {
                hint(
                    ui,
                    "The USB chip does not tell which board this is. Choose the name printed on it.",
                );
            }
            if let Some(board) = wanted {
                self.select_target(board);
            }
        });
    }

    fn upload_step(&mut self, ui: &mut Ui) {
        let done = matches!(self.first_upload.outcome, Some(Ok(())));
        step(ui, 3, "Upload the sketch", done, |ui| {
            let ready = self.connected() && self.board_ready() && !self.boards_loading;
            if self.first_upload.uploading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Compiling, then writing to the board. Leave it connected.");
                });
                return;
            }
            if !ready {
                hint(ui, "Finish the steps above first.");
            }
            let again = self.first_upload.outcome.is_some();
            let label = if again { "Upload again" } else { "Upload now" };
            let kind = if done {
                ButtonKind::Secondary
            } else {
                ButtonKind::Primary
            };
            if text_button(ui, label, kind, ready && !self.busy).clicked() {
                self.error = None;
                self.first_upload.outcome = None;
                self.first_upload.uploading = true;
                self.run_build(true);
                if self.active_build.is_none() {
                    self.first_upload_ended(false);
                }
            }
            if let Some(Err(reason)) = &self.first_upload.outcome {
                let colors = app_palette(ui);
                ui.add(Label::new(RichText::new(reason).color(colors.error)).wrap());
                hint(ui, "The full messages are in Output, behind this guide.");
            }
        });
    }

    fn result_step(&mut self, ui: &mut Ui) {
        step(ui, 4, "See it work", false, |ui| {
            let uploaded = matches!(self.first_upload.outcome, Some(Ok(())));
            let Some(baud) = self.sketch_baud() else {
                hint(
                    ui,
                    "This sketch sends no text. Watch the board: Blink flashes its small LED.",
                );
                return;
            };
            ui.label(format!(
                "The sketch talks at {baud} baud. Serial shows what it says."
            ));
            let label = "Open Serial";
            if text_button(ui, label, ButtonKind::Primary, uploaded && !self.busy).clicked() {
                if !self.monitoring() {
                    self.baud_rate = baud;
                    self.reconnect = None;
                    self.toggle_serial();
                }
                self.open_dock(ConsoleTab::Serial);
                self.first_upload.open = false;
            }
        });
    }
}

fn step(ui: &mut Ui, number: u8, title: &str, done: bool, body: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = SPACE_MD;
        let (mark, _) = ui.allocate_exact_size(egui::vec2(18.0, 20.0), egui::Sense::hover());
        if done {
            icons::paint_centered(
                ui.painter(),
                Icon::Check,
                mark.center(),
                15.0,
                colors.success,
            );
        } else {
            ui.painter().text(
                mark.center(),
                egui::Align2::CENTER_CENTER,
                number.to_string(),
                semibold(TEXT_BODY),
                colors.text_secondary,
            );
        }
        ui.vertical(|ui| {
            ui.label(
                RichText::new(title)
                    .font(semibold(TEXT_BODY))
                    .color(colors.text),
            );
            body(ui);
            ui.add_space(SPACE_SM);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_driver_is_named_by_its_chip() {
        let devices = "ROOT\\MEDIA\\0001\r\nUSB\\VID_1A86&PID_7523\\5&2A&0&3\r\n\
                       USB\\VID_1A86&PID_7523\\6&1\r\nusb\\vid_10c4&pid_ea60\\0001\r\n\
                       USB\\VID_046D&PID_C52B\\1\r\nUSB\\VID_1";
        let chips: Vec<_> = drivers_in(devices).iter().map(|d| d.chip).collect();
        assert_eq!(chips, ["CH340", "CP210x"]);
    }

    #[test]
    fn the_speed_comes_from_the_sketch() {
        assert_eq!(baud_in("void setup() {\n  Serial.begin(9600);"), Some(9600));
        assert_eq!(baud_in("Serial.begin(115200, SERIAL_8N1);"), Some(115_200));
        assert_eq!(baud_in("// Serial.begin(9600);"), None);
        assert_eq!(baud_in("Serial.begin(SPEED);"), None);
    }

    #[test]
    fn only_boards_with_their_own_identity_are_recognised() {
        let port = |vid, pid| SerialPortInfo {
            name: "COM9".into(),
            description: None,
            vid,
            pid,
            serial_number: None,
        };
        assert_eq!(
            recognise(&port(Some(0x2341), Some(0x43))),
            Some("arduino:avr:uno")
        );
        assert_eq!(recognise(&port(Some(0x1a86), Some(0x7523))), None);
        assert_eq!(recognise(&port(None, None)), None);
        for id in ["uno", "mega", "leonardo", "micro"] {
            let id = format!("arduino:avr:{id}");
            assert!(
                kiln_build::catalog::STARTERS.iter().any(|b| b.id == id),
                "{id}"
            );
        }
    }
}
