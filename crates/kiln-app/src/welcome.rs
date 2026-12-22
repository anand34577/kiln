//! The start screen: open or create a project, pick up a recent one, and see
//! whether the toolchains are ready.

use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Layout, Painter, Rect, RichText, ScrollArea, Shape,
    Stroke, Ui,
};

use crate::{
    app::KilnApp,
    components::{
        action_button, field, hairline, icon_button, led, list_row, submitted, text_at,
        text_button, ButtonKind,
    },
    icons::{self, Icon},
    theme::{
        palette, semibold, Palette, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XL, SPACE_XS, TEXT_BODY,
        TEXT_SMALL,
    },
};

/// The product mark: a geometric K drawn from three rounded strokes, matching
/// the application icon.
pub(crate) fn mark(p: &Painter, r: Rect, color: Color32) {
    let at = |x: f32, y: f32| r.min + vec2(x, y) * r.width();
    let width = (r.width() * 0.17).max(1.3);
    let stroke = Stroke::new(width, color);
    let stem_top = at(0.25, 0.12);
    let stem_bottom = at(0.25, 0.88);
    let joint = at(0.30, 0.5);
    let upper = at(0.78, 0.12);
    let lower = at(0.78, 0.88);
    for (from, to) in [(stem_top, stem_bottom), (joint, upper), (joint, lower)] {
        p.line_segment([from, to], stroke);
    }
    for point in [stem_top, stem_bottom, joint, upper, lower] {
        p.circle_filled(point, width / 2.0, color);
    }
}

impl KilnApp {
    pub(crate) fn show_welcome(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let area = ui.available_rect_before_wrap();
        let width = (area.width() - 96.0).min(900.0);
        ScrollArea::vertical()
            .id_salt("welcome")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(((area.height() - 560.0) * 0.4).max(28.0));
                let top = ui.cursor().min.y;
                let left = area.center().x - width / 2.0;
                let column = Rect::from_min_size(pos2(left, top), vec2(width, 10_000.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(column), |ui| {
                    ui.set_width(width);
                    let band = Rect::from_min_size(column.min, vec2(width, 212.0));
                    board(
                        ui.painter(),
                        Rect::from_min_max(pos2(left + width * 0.54, band.top()), band.max),
                        colors,
                    );
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(band.with_max_x(left + width * 0.5)),
                        |ui| self.start_actions(ui, &colors),
                    );
                    ui.advance_cursor_after_rect(band);
                    ui.add_space(SPACE_MD);
                    self.starter_grid(ui);
                    ui.add_space(SPACE_XL);
                    ui.spacing_mut().item_spacing.x = 40.0;
                    ui.columns(2, |columns| {
                        self.recent_projects(&mut columns[0], &colors);
                        self.toolchains(&mut columns[1], &colors);
                    });
                    ui.add_space(SPACE_XL);
                });
            });
    }

    fn start_actions(&mut self, ui: &mut Ui, colors: &Palette) {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(SPACE_LG);
        ui.label(
            RichText::new("Start building")
                .font(semibold(26.0))
                .color(colors.text),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new("Open an Arduino sketch or a PlatformIO project, or begin a new one.")
                .size(TEXT_BODY)
                .color(colors.text_secondary),
        );
        ui.add_space(SPACE_LG);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            if action_button(
                ui,
                "Open folder",
                Some(Icon::Folder),
                ButtonKind::Primary,
                true,
            )
            .clicked()
            {
                self.open_folder();
            }
            if action_button(
                ui,
                "New sketch",
                Some(Icon::Plus),
                ButtonKind::Secondary,
                true,
            )
            .clicked()
            {
                self.open_new_project();
            }
            if text_button(ui, "Try Blink", ButtonKind::Quiet, true)
                .on_hover_text("Create a working copy and open the guided dashboard")
                .clicked()
            {
                if let Err(e) = self.new_starter("Blink", crate::starters::EXAMPLES[0].2) {
                    self.error = Some(e.to_string());
                }
            }
        });
        ui.add_space(SPACE_MD);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            let width = ui.available_width() - 64.0;
            let path = field(ui, &mut self.open_path, "Or paste a folder path", width);
            let ready = !self.open_path.trim().is_empty();
            let clicked = text_button(ui, "Open", ButtonKind::Secondary, ready).clicked();
            if ready && (clicked || submitted(ui, &path)) {
                self.open_path_from_input();
            }
        });
    }

    fn recent_projects(&mut self, ui: &mut Ui, colors: &Palette) {
        ui.spacing_mut().item_spacing.y = 0.0;
        heading(ui, "Recent projects", colors);
        if self.settings.recent_projects.is_empty() {
            ui.add_space(SPACE_SM);
            ui.label(
                RichText::new("Projects you open are listed here.")
                    .size(TEXT_SMALL)
                    .color(colors.muted),
            );
        }
        let (mut open, mut forget) = (None, None);
        for path in &self.settings.recent_projects {
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent = path
                .parent()
                .map(|parent| parent.display().to_string())
                .unwrap_or_default();
            let (rect, response) = list_row(ui, 44.0, false, &name);
            let y = rect.center().y;
            let text = rect.width() - 74.0;
            icons::paint_centered(
                ui.painter(),
                Icon::Folder,
                pos2(rect.left() + 18.0, y),
                17.0,
                colors.muted,
            );
            for (offset, value, size, color) in [
                (-8.0, &name, TEXT_BODY, colors.text),
                (9.0, &parent, TEXT_SMALL, colors.muted),
            ] {
                text_at(
                    ui.painter(),
                    pos2(rect.left() + 36.0, y + offset),
                    Align2::LEFT_CENTER,
                    value,
                    FontId::proportional(size),
                    color,
                    text,
                );
            }
            let remove = Rect::from_center_size(pos2(rect.right() - 20.0, y), vec2(28.0, 28.0));
            if response.contains_pointer() || response.has_focus() {
                ui.scope_builder(egui::UiBuilder::new().max_rect(remove), |ui| {
                    if icon_button(ui, Icon::Close, false, "Remove from this list").clicked() {
                        forget = Some(path.clone());
                    }
                });
            }
            if response.clicked() {
                open = Some(path.clone());
            }
        }
        if let Some(path) = forget {
            self.settings
                .recent_projects
                .retain(|recent| *recent != path);
            self.persist_preferences();
        } else if let Some(path) = open {
            self.open_path = path.display().to_string();
            self.open_path_from_input();
        }
    }

    /// The bundled toolchain is copied into the user folder on first launch.
    /// Show how far that has got, and a way to try again or repair it.
    fn setup_row(&mut self, ui: &mut Ui, colors: &Palette) {
        use kiln_core::starter::Setup;
        match self.setup.clone() {
            Setup::Pending | Setup::Preparing { .. } => {
                let fraction = self.setup.fraction();
                ui.horizontal(|ui| {
                    ui.set_height(26.0);
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    ui.spinner();
                    ui.label(RichText::new("Bundled toolchain").color(colors.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{:.0}%", fraction * 100.0))
                                .size(TEXT_SMALL)
                                .color(colors.text_secondary),
                        );
                    });
                });
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_height(5.0)
                        .fill(colors.accent),
                );
                let text = match &self.setup {
                    Setup::Preparing { done, total } => format!(
                        "Copying {} of {} MB into your user folder. Builds wait until it is ready.",
                        done / 1_000_000,
                        total / 1_000_000
                    ),
                    _ => "Preparing the bundled Arduino CLI, AVR support and libraries.".into(),
                };
                ui.label(RichText::new(text).size(TEXT_SMALL).color(colors.muted));
                ui.add_space(SPACE_SM);
            }
            Setup::Failed(error) => {
                ui.horizontal(|ui| {
                    ui.set_height(26.0);
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    led(ui, colors.error);
                    ui.label(RichText::new("Bundled toolchain").color(colors.text));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Setup failed")
                                .size(TEXT_SMALL)
                                .color(colors.text_secondary),
                        );
                    });
                });
                ui.label(
                    RichText::new(error)
                        .size(TEXT_SMALL)
                        .color(colors.text_secondary),
                )
                .on_hover_text("The copy runs again from the kit beside Kiln.exe.");
                ui.add_space(SPACE_XS);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_SM;
                    if text_button(ui, "Retry setup", ButtonKind::Secondary, true).clicked() {
                        kiln_core::starter::retry();
                        self.setup = kiln_core::starter::setup();
                    }
                });
                ui.add_space(SPACE_SM);
            }
            _ => {}
        }
    }

    fn toolchains(&mut self, ui: &mut Ui, colors: &Palette) {
        ui.spacing_mut().item_spacing.y = 0.0;
        heading(ui, "Toolchains", colors);
        self.setup_row(ui, colors);
        ui.add_space(SPACE_SM);
        let missing = self.tools.iter().any(|(_, _, found)| found.is_none());
        for (name, program, found) in &self.tools {
            ui.horizontal(|ui| {
                ui.set_height(26.0);
                ui.spacing_mut().item_spacing.x = SPACE_SM;
                led(
                    ui,
                    if found.is_some() {
                        colors.success
                    } else {
                        colors.warning
                    },
                );
                ui.label(RichText::new(*name).color(colors.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (text, hover) = match found {
                        Some(path) => ("Ready", path.display().to_string()),
                        None => match *name {
                            crate::app::LANGUAGE_SERVER => (
                                "Not found",
                                "Optional: completion, hover, go-to-definition and formatting need clangd. Kiln also looks in the Arduino and PlatformIO tool folders, and the button below downloads and sets up the official binary. Or set a path in Preferences, under Tools."
                                    .to_owned(),
                            ),
                            _ => (
                                "Not found",
                                format!("Kiln looked for {}", program.display()),
                            ),
                        },
                    };
                    ui.label(
                        RichText::new(text)
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                    )
                    .on_hover_text(hover);
                });
            });
        }
        ui.add_space(SPACE_SM);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = SPACE_SM;
            if missing && text_button(ui, "Set tool paths", ButtonKind::Secondary, true).clicked() {
                self.settings_page = crate::dialogs::SettingsPage::Tools;
                self.open_settings();
            }
            let arduino = self
                .tools
                .first()
                .is_some_and(|(_, _, found)| found.is_some());
            if arduino && text_button(ui, "Boards Manager", ButtonKind::Secondary, true).clicked() {
                self.open_packages();
            }
            if arduino && text_button(ui, "Libraries", ButtonKind::Secondary, true).clicked() {
                self.open_libraries();
            }
        });
        // clangd is the one toolchain a click can install by itself.
        if self
            .tools
            .iter()
            .any(|(name, _, found)| *name == crate::app::LANGUAGE_SERVER && found.is_none())
        {
            ui.add_space(SPACE_SM);
            self.clangd_setup_controls(ui);
        }
    }
}

fn heading(ui: &mut Ui, text: &str, colors: &Palette) {
    ui.label(
        RichText::new(text)
            .font(semibold(TEXT_BODY))
            .color(colors.text),
    );
    ui.add_space(SPACE_SM);
    hairline(ui);
    ui.add_space(SPACE_SM);
}

// Oblique projection keeps the board crisp at fractional desktop scale factors.
fn board(p: &Painter, r: Rect, c: Palette) {
    let p = p.with_clip_rect(r);
    let scale = (r.width() / 430.).min(r.height() / 250.).min(1.05);
    let at =
        |x: f32, y: f32, z: f32| r.center() + vec2(x - y * 0.64, x * 0.32 + y * 0.82 - z) * scale;
    for x in -15..=15 {
        for y in -8..=8 {
            let d = r.center() + vec2(x as f32, y as f32) * 16.;
            p.circle_filled(d, 1., c.muted.gamma_multiply(0.18));
        }
    }
    let block =
        |x: f32, y: f32, w: f32, h: f32, z: f32, depth: f32, fill: Color32, line: Color32| {
            let face = |level| {
                vec![
                    at(x, y, level),
                    at(x + w, y, level),
                    at(x + w, y + h, level),
                    at(x, y + h, level),
                ]
            };
            let a = face(z);
            let b = face(z - depth);
            if depth > 0. {
                for i in [1, 2] {
                    p.add(Shape::convex_polygon(
                        vec![a[i], a[i + 1], b[i + 1], b[i]],
                        fill.gamma_multiply(0.55),
                        Stroke::new(1., line),
                    ));
                }
            }
            p.add(Shape::convex_polygon(a, fill, Stroke::new(1., line)));
        };

    let mask = c.surface_hover;
    let trace = c.accent.gamma_multiply(0.55);
    let pad = c.accent;
    let dielectric = c.sunken;
    let edge = c.border_strong;

    block(-136., -65., 272., 130., 0., 8., mask, edge);
    for i in 0..18 {
        let x = -119. + i as f32 * 14.;
        for side in [-1., 1.] {
            let y = side * 54.;
            let end = x * 0.35;
            p.add(Shape::line(
                vec![
                    at(x, y, 0.),
                    at(x, y * 0.8, 0.),
                    at(end, y * 0.46, 0.),
                    at(end, 0., 0.),
                ],
                Stroke::new(1., trace),
            ));
            p.circle_filled(at(x, y, 0.), 4.3 * scale, pad);
            p.circle_filled(at(x, y, 0.), 2.2 * scale, dielectric);
        }
    }
    for i in 0..10 {
        let d = -26. + i as f32 * 5.5;
        block(d, -36., 2., 72., 2., 0., trace, trace);
        block(-36., d, 72., 2., 2., 0., trace, trace);
    }
    block(-30., -30., 60., 60., 10., 8., dielectric, edge);
    mark(
        &p,
        Rect::from_center_size(at(0., 0., 10.), vec2(26., 26.) * scale),
        pad,
    );
    block(-151., -21., 48., 42., 15., 15., pad, dielectric);
    for i in 0..4 {
        block(
            -95. + i as f32 * 12.,
            -11.,
            6.,
            22.,
            5.,
            4.,
            dielectric,
            pad,
        );
        block(51. + i as f32 * 13., -28., 7., 14., 4., 3., dielectric, pad);
    }
    block(62., 3., 38., 28., 7., 7., dielectric, pad);
    p.circle_filled(at(81., 17., 8.), 8. * scale, pad);
    for (x, y) in [(111., -22.), (-84., 27.)] {
        p.circle_filled(at(x, y, 4.), 10. * scale, c.secondary.gamma_multiply(0.18));
        block(x - 4., y - 3., 8., 6., 5., 4., c.secondary, c.secondary);
    }
}
