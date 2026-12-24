//! The frameless window chrome: one header that carries the project, the board
//! link, the build controls and the window buttons, plus the resize handles the
//! operating system would otherwise provide.

use egui::viewport::ResizeDirection;
use egui::{
    pos2, vec2, Align, Color32, CornerRadius, CursorIcon, FontId, Layout, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, Ui, Vec2, ViewportCommand,
};
use kiln_project::{Project, ProjectKind};

use crate::{
    app::KilnApp,
    components::{action_button, focus_ring, icon_button, keycaps, measure, text_at, ButtonKind},
    icons::{self, Icon},
    theme::{
        palette, semibold, Palette, RADIUS_SM, SPACE_SM, TEXT_BODY, TEXT_SMALL, TITLEBAR_HEIGHT,
    },
    views::{board_label, menu_heading, menu_note, menu_row},
};

const CONTROL_WIDTH: f32 = 40.0;
const CONTROL_GLYPH: f32 = 9.0;
/// Windows uses this red for the close button across its own applications.
const CLOSE_HOVER: Color32 = Color32::from_rgb(0xc4, 0x2b, 0x1c);

#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    Maximize { maximized: bool },
    Close,
}

/// How the selected port relates to the hardware that is plugged in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Link {
    None,
    Missing,
    Present,
    Monitoring,
}

impl KilnApp {
    pub(crate) fn show_title_bar(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let maximized = ui
            .ctx()
            .input(|input| input.viewport().maximized)
            .unwrap_or(false);
        let bar = ui.max_rect();
        ui.painter().hline(
            bar.x_range(),
            bar.bottom() - 0.5,
            Stroke::new(1.0, colors.border),
        );
        // Registered before the buttons so they stay on top of the drag area.
        let drag = ui.interact(
            bar,
            ui.scope_id().with("title-bar-drag"),
            Sense::click_and_drag(),
        );

        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(15.0);
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            crate::welcome::mark(ui.painter(), mark, colors.accent);
            ui.add_space(SPACE_SM);
            if self.project.is_some() {
                self.project_menu(ui, &colors);
                ui.add_space(SPACE_SM);
                self.link_chip(ui, &colors);
                ui.add_space(SPACE_SM);
                ui.spacing_mut().item_spacing.x = 6.0;
                self.build_controls(ui, &colors);
            } else {
                ui.label(
                    RichText::new("Kiln")
                        .font(semibold(TEXT_BODY))
                        .color(colors.text),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                self.window_controls(ui, &colors, maximized);
                ui.add_space(SPACE_SM);
                if self.project.is_some() {
                    self.panel_toggles(ui);
                    ui.add_space(SPACE_SM);
                } else if action_button(ui, "AI", Some(Icon::Assistant), ButtonKind::Quiet, true)
                    .on_hover_text("Set up the AI assistant")
                    .clicked()
                {
                    self.open_settings();
                    self.settings_page = crate::dialogs::SettingsPage::Assistant;
                }
                if command_trigger(ui, &colors, self.compact_layout).clicked() {
                    self.open_command_palette();
                }
            });
        });

        // Windows restores a maximised window when its caption is dragged, so
        // the drag is handed over in both states.
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
    }

    fn project_menu(&mut self, ui: &mut Ui, colors: &Palette) {
        let name = self.project.as_ref().map(Project::name).unwrap_or_default();
        let dirty = self.has_changes();
        let limit = if self.compact_layout { 110.0 } else { 180.0 };
        let text = measure(ui, &name, semibold(TEXT_BODY)).size().x.min(limit);
        let (rect, response) = ui.allocate_exact_size(vec2(text + 34.0, 30.0), Sense::click());
        let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
        if response.hovered() || open {
            ui.painter()
                .rect_filled(rect, CornerRadius::same(RADIUS_SM), colors.surface_hover);
        }
        let label = text_at(
            ui.painter(),
            pos2(rect.left() + 8.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &name,
            semibold(TEXT_BODY),
            colors.text,
            limit,
        );
        let tail = pos2(label.right() + 12.0, rect.center().y);
        if dirty {
            ui.painter().circle_filled(tail, 3.0, colors.accent);
        } else {
            icons::paint_centered(ui.painter(), Icon::ChevronDown, tail, 12.0, colors.muted);
        }
        focus_ring(ui, rect, &response);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Project: {name}"))
        });
        let response = response.on_hover_text(if dirty {
            format!("{name} has unsaved changes")
        } else {
            self.project
                .as_ref()
                .map(|project| project.root().display().to_string())
                .unwrap_or_default()
        });

        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        let recents: Vec<_> = self
            .settings
            .recent_projects
            .iter()
            .filter(|path| Some(*path) != root.as_ref())
            .cloned()
            .collect();
        let (mut open_folder, mut recent) = (false, None);
        egui::Popup::menu(&response).width(300.0).show(|ui| {
            if menu_row(ui, "Open folder…", "Ctrl+O", false) {
                open_folder = true;
            }
            if menu_row(ui, "New sketch…", "Ctrl+N", false) {
                self.open_new_project();
            }
            if menu_row(ui, "Check setup…", "", false) {
                self.run_checks();
            }
            if !recents.is_empty() {
                ui.separator();
                menu_heading(ui, "Recent");
                for path in &recents {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let parent = path
                        .parent()
                        .map(|parent| parent.display().to_string())
                        .unwrap_or_default();
                    if menu_row(ui, &name, &parent, false) {
                        recent = Some(path.clone());
                    }
                }
            }
        });
        if open_folder {
            self.open_folder();
        }
        if let Some(path) = recent {
            self.open_path = path.display().to_string();
            self.open_path_from_input();
        }
    }

    pub(crate) fn link(&self) -> Link {
        if self.selected_port.is_empty() {
            Link::None
        } else if self.monitoring() {
            Link::Monitoring
        } else if self.studio.matches_port(&self.ports, &self.selected_port) {
            Link::Present
        } else {
            Link::Missing
        }
    }

    /// The board and the port it is reached through, joined by a trace whose
    /// node shows the state of the connection.
    fn link_chip(&mut self, ui: &mut Ui, colors: &Palette) {
        let arduino = self.project.as_ref().map(Project::kind) == Some(ProjectKind::Arduino);
        let board = if self.project.as_ref().map(Project::kind) == Some(ProjectKind::MicroPython) {
            "MicroPython".into()
        } else if arduino {
            board_label(&self.boards, &self.selected_board)
        } else {
            self.selected_environment.clone()
        };
        let link = self.link();
        let port = if link == Link::None {
            "No port".to_owned()
        } else {
            self.selected_port.clone()
        };
        let font = FontId::proportional(TEXT_SMALL + 0.5);
        let mono = FontId::monospace(TEXT_SMALL);
        let (board_limit, port_limit) = if self.compact_layout {
            (120.0, 84.0)
        } else {
            (190.0, 130.0)
        };
        let board_width = measure(ui, &board, font.clone()).size().x.min(board_limit) + 1.0;
        let port_width = measure(ui, &port, mono.clone()).size().x.min(port_limit) + 1.0;
        let left_width = 30.0 + board_width + 8.0;
        let trace = 26.0;
        let total = left_width + trace + 8.0 + port_width + 12.0;
        let (rect, _) = ui.allocate_exact_size(vec2(total, 30.0), Sense::hover());
        let split = rect.left() + left_width + trace / 2.0;
        let board_rect = Rect::from_min_max(rect.min, pos2(split, rect.bottom()));
        let port_rect = Rect::from_min_max(pos2(split, rect.top()), rect.max);
        let id = ui.scope_id().with("link-chip");
        let board_response = ui.interact(board_rect, id.with("board"), Sense::click());
        let port_response = ui.interact(port_rect, id.with("port"), Sense::click());

        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(RADIUS_SM),
            colors.sunken,
            Stroke::new(1.0, colors.border),
            StrokeKind::Inside,
        );
        for (part, response) in [(board_rect, &board_response), (port_rect, &port_response)] {
            if response.hovered() {
                painter.with_clip_rect(part).rect_filled(
                    rect.shrink(1.0),
                    CornerRadius::same(RADIUS_SM - 1),
                    colors.surface_hover,
                );
            }
        }
        let y = rect.center().y;
        icons::paint_centered(
            painter,
            Icon::Boards,
            pos2(rect.left() + 17.0, y),
            17.0,
            colors.muted,
        );
        text_at(
            painter,
            pos2(rect.left() + 30.0, y),
            egui::Align2::LEFT_CENTER,
            &board,
            font,
            colors.text,
            board_limit,
        );
        let (tone, note) = match link {
            Link::None => (colors.muted, "Choose the port your board is on"),
            Link::Missing => (
                colors.warning,
                "The selected device is not available on this port",
            ),
            Link::Present => (colors.secondary, "Board detected on this port"),
            Link::Monitoring => (colors.secondary, "Serial monitor is open on this port"),
        };
        let start = rect.left() + left_width;
        let wire = Stroke::new(1.5, tone);
        if matches!(link, Link::None | Link::Missing) {
            // An open circuit: two stubs with a gap at the node.
            painter.hline(start..=split - 5.0, y, wire);
            painter.hline(split + 5.0..=start + trace, y, wire);
            painter.circle_stroke(pos2(split, y), 2.5, wire);
        } else {
            painter.hline(start..=start + trace, y, wire);
            painter.circle_filled(pos2(split, y), 3.5, tone);
            if link == Link::Monitoring {
                painter.circle_stroke(pos2(split, y), 6.0, Stroke::new(1.0, tone));
            }
        }
        text_at(
            painter,
            pos2(start + trace + 8.0, y),
            egui::Align2::LEFT_CENTER,
            &port,
            mono,
            if link == Link::None {
                colors.muted
            } else {
                colors.text
            },
            port_limit,
        );
        focus_ring(ui, board_rect, &board_response);
        focus_ring(ui, port_rect, &port_response);
        board_response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Board: {board}"))
        });
        port_response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Port: {port}. {note}"))
        });
        let board_response = board_response.on_hover_text(if arduino {
            format!("Board: {}", self.selected_board)
        } else {
            format!("PlatformIO environment: {board}")
        });
        let port_response = port_response.on_hover_text(note);
        self.board_popup(&board_response, arduino);
        self.port_popup(&port_response);
    }

    fn board_popup(&mut self, response: &Response, arduino: bool) {
        let mut chosen = None;
        let mut packages = false;
        let mut options = false;
        egui::Popup::menu(response)
            .width(340.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                menu_heading(
                    ui,
                    if arduino {
                        "Board"
                    } else {
                        "PlatformIO environment"
                    },
                );
                if self.boards_loading && self.boards.is_empty() {
                    menu_note(ui, "Loading boards…");
                } else if self.boards.is_empty() {
                    menu_note(
                        ui,
                        if arduino {
                            "Choose any board to set up its tools."
                        } else {
                            "platformio.ini has no [env:…] sections."
                        },
                    );
                }
                chosen = self.target_list(ui, 320.0);
                if arduino {
                    ui.separator();
                    if menu_row(ui, "Board options…", "", false) {
                        options = true;
                        ui.close();
                    }
                    if menu_row(ui, "Install boards…", "", false) {
                        packages = true;
                        ui.close();
                    }
                }
                if chosen.is_some() {
                    ui.close();
                }
            });
        if let Some(id) = chosen {
            self.select_listed_target(id);
        }
        if options {
            self.show_activity(crate::app::Activity::Boards);
        }
        if packages {
            self.open_packages();
        }
    }

    fn port_popup(&mut self, response: &Response) {
        let mut chosen = None;
        let mut rescan = false;
        egui::Popup::menu(response).width(300.0).show(|ui| {
            menu_heading(ui, "Port");
            if self.ports.is_empty() {
                menu_note(
                    ui,
                    "No serial ports found. Plug in a board; this list refreshes automatically.",
                );
            }
            for port in &self.ports {
                let detail = port.description.as_deref().unwrap_or_default();
                if menu_row(ui, &port.name, detail, self.selected_port == port.name) {
                    chosen = Some(port.name.clone());
                }
            }
            if self.link() == Link::Missing {
                menu_row(ui, &self.selected_port, "device unavailable", true);
            }
            ui.separator();
            if !self.selected_port.is_empty() && menu_row(ui, "Use no port", "", false) {
                chosen = Some(String::new());
            }
            if menu_row(ui, "Rescan ports", "", false) {
                rescan = true;
            }
        });
        if rescan {
            self.refresh_ports();
        }
        if let Some(port) = chosen {
            self.select_port(port);
        }
    }

    fn build_controls(&mut self, ui: &mut Ui, colors: &Palette) {
        if let Some(job) = self.active_build {
            if action_button(ui, "Stop", Some(Icon::Stop), ButtonKind::Secondary, true)
                .on_hover_text("Stop the running build")
                .clicked()
            {
                if let Err(error) = self.jobs.cancel(job) {
                    self.error = Some(error.to_string());
                }
            }
            ui.add_space(2.0);
            ui.add(egui::Spinner::new().size(14.0).color(colors.accent));
            if let Some(started) = self.build_started {
                let seconds = started.elapsed().as_secs();
                ui.label(
                    RichText::new(format!("{}:{:02}", seconds / 60, seconds % 60))
                        .font(FontId::monospace(TEXT_SMALL))
                        .color(colors.text_secondary),
                )
                .on_hover_text("How long this build has been running");
            }
            return;
        }
        let ready = !self.busy && !self.packages.running && !self.agent_busy;
        if action_button(ui, "Verify", Some(Icon::Check), ButtonKind::Primary, ready)
            .on_hover_text("Compile the project  (Ctrl+R)")
            .clicked()
        {
            self.run_build(false);
        }
        if action_button(
            ui,
            "Upload",
            Some(Icon::Upload),
            ButtonKind::Secondary,
            ready,
        )
        .on_hover_text("Compile and flash the board  (Ctrl+U)")
        .clicked()
        {
            self.run_build(true);
        }
    }

    fn panel_toggles(&mut self, ui: &mut Ui) {
        let mut changed = false;
        let assistant = if self.compact_layout {
            icon_button(
                ui,
                Icon::Assistant,
                self.assistant_open,
                "AI assistant  (Ctrl+Shift+A)",
            )
        } else {
            action_button(
                ui,
                "AI assistant",
                Some(Icon::Assistant),
                ButtonKind::Quiet,
                true,
            )
            .on_hover_text("AI assistant  (Ctrl+Shift+A)")
        };
        assistant.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::Role::Button,
                true,
                self.assistant_open,
                "Toggle AI assistant panel",
            )
        });
        if assistant.clicked() {
            self.assistant_open = !self.assistant_open;
            changed = true;
        }
        if icon_button(
            ui,
            Icon::PanelBottom,
            self.console_open,
            "Bottom panel  (Ctrl+J)",
        )
        .clicked()
        {
            self.console_open = !self.console_open;
            changed = true;
        }
        if icon_button(ui, Icon::PanelLeft, self.sidebar_open, "Sidebar  (Ctrl+B)").clicked() {
            self.sidebar_open = !self.sidebar_open;
            changed = true;
        }
        if changed {
            self.persist_preferences();
        }
    }

    fn window_controls(&self, ui: &mut Ui, colors: &Palette, maximized: bool) {
        if window_control(ui, WindowControl::Close, colors)
            .on_hover_text("Close")
            .clicked()
        {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
        }
        if window_control(ui, WindowControl::Maximize { maximized }, colors)
            .on_hover_text(if maximized { "Restore" } else { "Maximise" })
            .clicked()
        {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
        }
        if window_control(ui, WindowControl::Minimize, colors)
            .on_hover_text("Minimise")
            .clicked()
        {
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
        }
    }

    /// Resize handles for the frameless window. Hit testing uses the pointer
    /// position instead of widgets so it also works above the panels that fill
    /// the window.
    pub(crate) fn show_window_edges(&self, context: &egui::Context) {
        if context
            .input(|input| input.viewport().maximized)
            .unwrap_or(false)
        {
            return;
        }
        let colors = palette(self.settings.theme);
        context
            .layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique("window-border"),
            ))
            .rect_stroke(
                context.viewport_rect(),
                CornerRadius::ZERO,
                Stroke::new(1.0, colors.border_strong),
                StrokeKind::Inside,
            );
        let Some(position) = context.input(|input| input.pointer.interact_pos()) else {
            return;
        };
        let Some((cursor, direction)) = resize_zone(context.viewport_rect(), position) else {
            return;
        };
        // A drag that merely passes over the edge keeps its own cursor.
        let pressed = context.input(|input| input.pointer.primary_pressed());
        if !pressed && context.input(|input| input.pointer.any_down()) {
            return;
        }
        context.set_cursor_icon(cursor);
        if pressed {
            context.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

/// Which resize direction a screen position belongs to, if any. The straight
/// edges are thin so controls next to them keep their clicks; corners reach
/// further along both edges because they are hard to hit.
fn resize_zone(screen: Rect, position: Pos2) -> Option<(CursorIcon, ResizeDirection)> {
    const EDGE: f32 = 4.0;
    const CORNER: f32 = 14.0;
    let left = position.x - screen.left();
    let right = screen.right() - position.x;
    let top = position.y - screen.top();
    let bottom = screen.bottom() - position.y;
    let corner = |a: f32, b: f32| a.min(b) <= EDGE && a.max(b) <= CORNER;
    Some(if corner(left, top) {
        (CursorIcon::ResizeNorthWest, ResizeDirection::NorthWest)
    } else if corner(right, top) {
        (CursorIcon::ResizeNorthEast, ResizeDirection::NorthEast)
    } else if corner(left, bottom) {
        (CursorIcon::ResizeSouthWest, ResizeDirection::SouthWest)
    } else if corner(right, bottom) {
        (CursorIcon::ResizeSouthEast, ResizeDirection::SouthEast)
    } else if left <= EDGE {
        (CursorIcon::ResizeWest, ResizeDirection::West)
    } else if right <= EDGE {
        (CursorIcon::ResizeEast, ResizeDirection::East)
    } else if top <= EDGE {
        (CursorIcon::ResizeNorth, ResizeDirection::North)
    } else if bottom <= EDGE {
        (CursorIcon::ResizeSouth, ResizeDirection::South)
    } else {
        return None;
    })
}

/// The palette trigger: a quiet field that states its shortcut.
fn command_trigger(ui: &mut Ui, colors: &Palette, compact: bool) -> Response {
    if compact {
        return icon_button(ui, Icon::Search, false, "Search commands  (Ctrl+K)");
    }
    let (rect, response) = ui.allocate_exact_size(vec2(204.0, 28.0), Sense::click());
    ui.painter().rect(
        rect,
        CornerRadius::same(RADIUS_SM),
        colors.sunken,
        Stroke::new(
            1.0,
            if response.hovered() {
                colors.border_strong
            } else {
                colors.border
            },
        ),
        StrokeKind::Inside,
    );
    let y = rect.center().y;
    icons::paint_centered(
        ui.painter(),
        Icon::Search,
        pos2(rect.left() + 15.0, y),
        14.0,
        colors.muted,
    );
    let left = keycaps(ui.painter(), pos2(rect.right() - 6.0, y), "Ctrl+K", colors);
    text_at(
        ui.painter(),
        pos2(rect.left() + 28.0, y),
        egui::Align2::LEFT_CENTER,
        "Search commands",
        FontId::proportional(TEXT_SMALL),
        colors.muted,
        left - rect.left() - 34.0,
    );
    focus_ring(ui, rect, &response);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, "Search commands, Ctrl+K")
    });
    response
}

fn window_control(ui: &mut Ui, control: WindowControl, colors: &Palette) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(CONTROL_WIDTH, TITLEBAR_HEIGHT), Sense::click());
    let close = matches!(control, WindowControl::Close);
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::ZERO,
            if close {
                CLOSE_HOVER
            } else {
                colors.surface_hover
            },
        );
    }
    let name = match control {
        WindowControl::Minimize => "Minimise",
        WindowControl::Maximize { maximized: true } => "Restore",
        WindowControl::Maximize { .. } => "Maximise",
        WindowControl::Close => "Close",
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let color = if response.hovered() {
        if close {
            Color32::WHITE
        } else {
            colors.text
        }
    } else {
        colors.text_secondary
    };
    let center = rect.center() + vec2(0.0, 0.5);
    let stroke = Stroke::new(1.25, color);
    let half = CONTROL_GLYPH / 2.0;
    let painter = ui.painter();
    match control {
        WindowControl::Minimize => {
            painter.line_segment(
                [
                    pos2(center.x - half, center.y + 0.5),
                    pos2(center.x + half, center.y + 0.5),
                ],
                stroke,
            );
        }
        WindowControl::Maximize { maximized: false } => {
            painter.rect_stroke(
                Rect::from_center_size(center, Vec2::splat(CONTROL_GLYPH)),
                CornerRadius::same(1),
                stroke,
                StrokeKind::Inside,
            );
        }
        WindowControl::Maximize { maximized: true } => {
            let back = Rect::from_center_size(center + vec2(-1.6, -1.6), Vec2::splat(7.6));
            let front = Rect::from_center_size(center + vec2(1.6, 1.6), Vec2::splat(7.6));
            painter.rect_stroke(back, CornerRadius::same(1), stroke, StrokeKind::Inside);
            painter.rect_filled(front, CornerRadius::same(1), colors.background);
            painter.rect_stroke(front, CornerRadius::same(1), stroke, StrokeKind::Inside);
        }
        WindowControl::Close => {
            painter.line_segment(
                [
                    pos2(center.x - half + 0.6, center.y - half + 0.6),
                    pos2(center.x + half - 0.6, center.y + half - 0.6),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    pos2(center.x + half - 0.6, center.y - half + 0.6),
                    pos2(center.x - half + 0.6, center.y + half - 0.6),
                ],
                stroke,
            );
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::KilnApp;
    use kiln_core::{Settings, SettingsStore};

    const VIEWPORT: Vec2 = Vec2::new(1200.0, 760.0);

    fn app(directory: &std::path::Path) -> (egui::Context, KilnApp) {
        let context = egui::Context::default();
        let app = KilnApp::new(
            &context,
            tokio::runtime::Handle::current(),
            SettingsStore::new(directory.join("settings.toml")),
            Settings::default(),
            None,
        );
        (context, app)
    }

    /// Runs one frame and returns every viewport command the shell emitted.
    fn frame(
        context: &egui::Context,
        app: &mut KilnApp,
        events: Vec<egui::Event>,
    ) -> Vec<ViewportCommand> {
        let mut output = context.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, VIEWPORT)),
                ..Default::default()
            },
            |ui| app.render(ui),
        );
        output.textures_delta.clear();
        output
            .viewport_output
            .into_values()
            .flat_map(|viewport| viewport.commands)
            .collect()
    }

    fn pointer(position: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn settle(context: &egui::Context, app: &mut KilnApp) {
        frame(context, app, Vec::new());
        frame(context, app, Vec::new());
    }

    #[tokio::test]
    async fn window_controls_emit_viewport_commands() {
        let directory = tempfile::tempdir().unwrap();
        let (context, mut app) = app(directory.path());
        settle(&context, &mut app);

        let title_y = TITLEBAR_HEIGHT / 2.0;
        let close = egui::pos2(VIEWPORT.x - CONTROL_WIDTH / 2.0, title_y);
        let maximise = egui::pos2(VIEWPORT.x - CONTROL_WIDTH * 1.5, title_y);
        let minimise = egui::pos2(VIEWPORT.x - CONTROL_WIDTH * 2.5, title_y);

        let commands = frame(
            &context,
            &mut app,
            vec![
                egui::Event::PointerMoved(close),
                pointer(close, true),
                pointer(close, false),
            ],
        );
        assert!(
            commands.iter().any(|c| matches!(c, ViewportCommand::Close)),
            "expected a close command, got {commands:?}"
        );

        let commands = frame(
            &context,
            &mut app,
            vec![
                egui::Event::PointerMoved(maximise),
                pointer(maximise, true),
                pointer(maximise, false),
            ],
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, ViewportCommand::Maximized(true))),
            "expected maximising, got {commands:?}"
        );

        let commands = frame(
            &context,
            &mut app,
            vec![
                egui::Event::PointerMoved(minimise),
                pointer(minimise, true),
                pointer(minimise, false),
            ],
        );
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, ViewportCommand::Minimized(true))),
            "expected minimising, got {commands:?}"
        );
    }

    #[tokio::test]
    async fn dragging_the_title_bar_starts_a_window_drag() {
        let directory = tempfile::tempdir().unwrap();
        let (context, mut app) = app(directory.path());
        settle(&context, &mut app);

        let start = egui::pos2(320.0, TITLEBAR_HEIGHT / 2.0);
        frame(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(start), pointer(start, true)],
        );
        let commands = frame(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(360.0, 90.0))],
        );
        let commands = if commands.is_empty() {
            frame(
                &context,
                &mut app,
                vec![egui::Event::PointerMoved(egui::pos2(400.0, 120.0))],
            )
        } else {
            commands
        };
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, ViewportCommand::StartDrag)),
            "expected a window drag, got {commands:?}"
        );
    }

    #[tokio::test]
    async fn screen_edges_resize_the_window() {
        let directory = tempfile::tempdir().unwrap();
        let (context, mut app) = app(directory.path());
        settle(&context, &mut app);

        let edge = egui::pos2(VIEWPORT.x - 2.0, VIEWPORT.y / 2.0);
        let mut commands = frame(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(edge), pointer(edge, true)],
        );
        commands.extend(frame(
            &context,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(edge.x - 40.0, edge.y))],
        ));
        assert!(
            commands.iter().any(|command| matches!(
                command,
                ViewportCommand::BeginResize(ResizeDirection::East)
            )),
            "expected an east resize, got {commands:?}"
        );
    }

    #[test]
    fn resize_zones_cover_every_edge_and_corner() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1000.0, 600.0));
        let zone = |x: f32, y: f32| resize_zone(screen, pos2(x, y)).map(|(_, direction)| direction);
        assert_eq!(zone(2.0, 2.0), Some(ResizeDirection::NorthWest));
        assert_eq!(zone(998.0, 2.0), Some(ResizeDirection::NorthEast));
        assert_eq!(zone(2.0, 598.0), Some(ResizeDirection::SouthWest));
        assert_eq!(zone(998.0, 598.0), Some(ResizeDirection::SouthEast));
        assert_eq!(zone(500.0, 2.0), Some(ResizeDirection::North));
        assert_eq!(zone(500.0, 598.0), Some(ResizeDirection::South));
        assert_eq!(zone(2.0, 300.0), Some(ResizeDirection::West));
        assert_eq!(zone(998.0, 300.0), Some(ResizeDirection::East));
        assert_eq!(zone(500.0, 300.0), None);
        // Controls that sit a few points from an edge keep their clicks: the
        // title bar, the rail, scroll bars and the close button.
        assert_eq!(zone(500.0, 19.0), None);
        assert_eq!(zone(12.0, 300.0), None);
        assert_eq!(zone(990.0, 300.0), None);
        assert_eq!(zone(985.0, 12.0), None);
    }

    #[test]
    fn icon_bytes_match_the_declared_size() {
        let icon = crate::window_icon();
        assert_eq!(icon.width, 128);
        assert_eq!(icon.height, 128);
        assert_eq!(icon.rgba.len(), 128 * 128 * 4);
    }
}
