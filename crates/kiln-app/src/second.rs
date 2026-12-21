use crate::{
    app::KilnApp,
    components::{combo, text_button, ButtonKind},
    monitor::Monitor,
    theme::{SPACE_SM, SPACE_XS},
};
use kiln_serial::{service::SerialEvent, SerialSession};
use std::{fs::File, io::Write, sync::Arc};

#[derive(Default)]
pub(crate) struct Second {
    pub primary: Option<File>,
    secondary: Option<File>,
    session: Option<Arc<SerialSession>>,
    port: String,
    baud: u32,
    monitor: Monitor,
    input: String,
}
impl Second {
    pub fn connected(&self) -> bool {
        self.session.is_some()
    }
    pub fn owns(&self, port: &str) -> bool {
        self.connected() && self.port.eq_ignore_ascii_case(port)
    }
}
pub fn log(file: &mut Option<File>, data: &[u8], error: &mut Option<String>) {
    if let Some(f) = file {
        if let Err(e) = f.write_all(data) {
            *error = Some(format!("Serial logging stopped: {e}"));
            *file = None;
        }
    }
}
fn button(ui: &mut egui::Ui, file: &mut Option<File>, name: &str, error: &mut Option<String>) {
    if file.is_some() {
        if text_button(ui, &format!("Stop log {name}"), ButtonKind::Secondary, true).clicked() {
            *file = None;
        }
    } else if text_button(ui, &format!("Log {name}"), ButtonKind::Secondary, true)
        .on_hover_text(format!("Record Board {name} to a new file"))
        .clicked()
    {
        if let Some(p) = rfd::FileDialog::new()
            .set_file_name(format!("serial-{name}.log"))
            .save_file()
        {
            match File::create_new(p) {
                Ok(f) => *file = Some(f),
                Err(e) => *error = Some(format!("Choose a new log file: {e}")),
            }
        }
    }
}
impl KilnApp {
    pub(crate) fn poll_second(&mut self) {
        let b = &mut self.second;
        let Some(s) = b.session.clone() else { return };
        for _ in 0..128 {
            match s.try_recv() {
                None => break,
                Some(SerialEvent::Data(data)) => {
                    log(&mut b.secondary, &data, &mut self.error);
                    b.monitor.push(&data);
                }
                Some(SerialEvent::Error(e)) => self.error = Some(format!("{}: {e}", b.port)),
                Some(SerialEvent::Closed) => {
                    b.session = None;
                    b.secondary = None;
                    break;
                }
            }
        }
    }
    pub(crate) fn second_controls(&mut self, ui: &mut egui::Ui) {
        let live = self.monitoring();
        let b = &mut self.second;
        if b.baud == 0 {
            b.baud = 115200;
        }
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(SPACE_SM, SPACE_XS);
                    ui.add_enabled_ui(live || b.primary.is_some(), |ui| {
                        button(ui, &mut b.primary, "A", &mut self.error)
                    });
                    ui.separator();
                    ui.label("Board B")
                        .on_hover_text("Monitor a second serial port");
                    if b.connected() {
                        ui.label(format!("{} · {}", b.port, b.baud));
                        if text_button(ui, "Disconnect", ButtonKind::Secondary, true).clicked() {
                            b.session = None;
                            b.secondary = None;
                        } else {
                            button(ui, &mut b.secondary, "B", &mut self.error);
                        }
                    } else {
                        combo("second-port")
                            .width(88.0)
                            .selected_text(if b.port.is_empty() { "Port" } else { &b.port })
                            .show_ui(ui, |ui| {
                                for p in &self.ports {
                                    if !p.name.eq_ignore_ascii_case(&self.selected_port) {
                                        ui.selectable_value(&mut b.port, p.name.clone(), &p.name);
                                    }
                                }
                            });
                        ui.add(
                            egui::DragValue::new(&mut b.baud)
                                .range(1..=4_000_000)
                                .suffix(" baud"),
                        );
                        let ready = !self.busy
                            && !b.port.eq_ignore_ascii_case(&self.selected_port)
                            && self.ports.iter().any(|port| port.name == b.port);
                        if text_button(ui, "Connect", ButtonKind::Secondary, ready).clicked() {
                            match SerialSession::open(b.port.clone(), b.baud) {
                                Ok(s) => {
                                    b.session = Some(s);
                                    b.monitor.clear();
                                    b.input.clear();
                                }
                                Err(e) => self.error = Some(e.to_string()),
                            }
                        }
                    }
                })
            });
        if let Some(s) = &b.session {
            egui::Panel::right("board-b")
                .resizable(true)
                .default_size(ui.available_width() * 0.45)
                .frame(egui::Frame::new().inner_margin(egui::Margin::same(SPACE_SM as i8)))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut b.input)
                                .desired_width(120.)
                                .hint_text("Board B"),
                        );
                        if ui.button("Send LF").clicked() {
                            if let Err(e) = s.write(format!("{}\n", b.input).into_bytes()) {
                                self.error = Some(e.to_string());
                            } else {
                                b.input.clear();
                            }
                        }
                        if ui.button("Clear").clicked() {
                            b.monitor.clear();
                        }
                    });
                    ui.add_space(SPACE_SM);
                    let lines = b.monitor.shown();
                    let color = ui.visuals().text_color();
                    crate::dock::log_rows(ui, "board-b-lines", lines.len(), |i| {
                        (lines[i].1.into(), color)
                    });
                });
        }
    }
}
#[test]
fn records_split_binary_input() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("stream");
    let mut f = Some(File::create_new(&p).unwrap());
    let mut e = None;
    log(&mut f, &[0, 255], &mut e);
    log(&mut f, b"hi", &mut e);
    assert!(e.is_none());
    assert_eq!(std::fs::read(p).unwrap(), [0, 255, 104, 105]);
}
