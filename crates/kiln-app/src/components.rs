//! The shared widget vocabulary: buttons, list rows, fields, meters and empty
//! states.
//!
//! Every clickable control here draws its own hover, pressed, focus and disabled
//! state and reports a name to assistive technology, so views never have to.

use std::sync::Arc;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Frame, Galley, Painter, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

use crate::{
    icons::{self, Icon},
    theme::{
        palette, semibold, Palette, RADIUS_SM, RADIUS_XS, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS,
        TEXT_BODY, TEXT_META, TEXT_SMALL,
    },
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ButtonKind {
    Primary,
    Secondary,
    Quiet,
}

pub(crate) fn app_palette(ui: &Ui) -> Palette {
    palette(crate::theme::active_theme(ui.ctx()))
}

fn app_metrics(ui: &Ui) -> crate::theme::Metrics {
    crate::theme::active_metrics(ui.ctx())
}

pub(crate) fn focus_ring(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(RADIUS_SM),
            Stroke::new(1.5, app_palette(ui).accent),
            StrokeKind::Inside,
        );
    }
}

/// The fill of a flat control for its current state.
fn state_fill(ui: &Ui, response: &Response, selected: bool, enabled: bool) -> Color32 {
    let colors = app_palette(ui);
    if selected || (enabled && response.is_pointer_button_down_on()) {
        colors.surface_active
    } else if enabled && response.hovered() {
        colors.surface_hover
    } else {
        Color32::TRANSPARENT
    }
}

fn click_sense(enabled: bool) -> Sense {
    if enabled {
        Sense::click()
    } else {
        Sense::hover()
    }
}

pub(crate) fn hairline(ui: &mut Ui) {
    let colors = app_palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, colors.border);
}

/// Paint one line at most `width` wide, ending in an ellipsis when it does not
/// fit, and return the rectangle it covers.
pub(crate) fn text_at(
    painter: &Painter,
    position: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = painter.layout_job(job);
    let rect = align.anchor_size(position, galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

/// Lay out text whose colour is decided later, once the hover state is known.
pub(crate) fn measure(ui: &Ui, text: &str, font: FontId) -> Arc<Galley> {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, Color32::PLACEHOLDER)
}

pub(crate) fn icon_button(ui: &mut Ui, icon: Icon, selected: bool, tooltip: &str) -> Response {
    icon_button_sized(ui, icon, selected, true, tooltip)
}

/// The size an icon button takes, tied to the control height of the density.
const ICON_BUTTON: f32 = 30.0;

pub(crate) fn icon_button_enabled(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    icon_button_sized(ui, icon, selected, enabled, tooltip)
}

fn icon_button_sized(
    ui: &mut Ui,
    icon: Icon,
    selected: bool,
    enabled: bool,
    tooltip: &str,
) -> Response {
    let colors = app_palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(ICON_BUTTON), click_sense(enabled));
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(RADIUS_SM),
        state_fill(ui, &response, false, enabled),
    );
    let color = if !enabled {
        colors.muted.gamma_multiply(0.45)
    } else if selected || response.hovered() {
        colors.text
    } else {
        colors.muted
    };
    icons::paint_centered(ui.painter(), icon, rect.center(), 16.0, color);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, tooltip));
    focus_ring(ui, rect, &response);
    response.on_hover_text(tooltip)
}

pub(crate) fn rail_button(ui: &mut Ui, icon: Icon, selected: bool, tooltip: &str) -> Response {
    let colors = app_palette(ui);
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(RADIUS_SM),
        state_fill(ui, &response, selected, true),
    );
    let color = if selected || response.hovered() {
        colors.text
    } else {
        colors.muted
    };
    icons::paint_centered(ui.painter(), icon, rect.center(), 19.0, color);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, tooltip));
    focus_ring(ui, rect, &response);
    response.on_hover_text(tooltip)
}

pub(crate) fn action_button(
    ui: &mut Ui,
    label: &str,
    icon: Option<Icon>,
    kind: ButtonKind,
    enabled: bool,
) -> Response {
    let colors = app_palette(ui);
    let font = if kind == ButtonKind::Primary {
        semibold(TEXT_SMALL + 0.5)
    } else {
        FontId::proportional(TEXT_SMALL + 0.5)
    };
    let galley = measure(ui, label, font);
    let icon_width = if icon.is_some() { 14.0 + 7.0 } else { 0.0 };
    let size = vec2(
        galley.size().x + icon_width + SPACE_MD * 2.0,
        app_metrics(ui).control - 2.0,
    );
    let (rect, response) = ui.allocate_exact_size(size, click_sense(enabled));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));

    let hovered = enabled && response.hovered();
    let flat = state_fill(ui, &response, false, enabled);
    let (fill, stroke, text_color) = match kind {
        ButtonKind::Quiet if !enabled => (flat, flat, colors.muted.gamma_multiply(0.6)),
        _ if !enabled => (
            colors.surface_hover.gamma_multiply(0.6),
            Color32::TRANSPARENT,
            colors.muted.gamma_multiply(0.75),
        ),
        ButtonKind::Primary => (
            if hovered && !response.is_pointer_button_down_on() {
                colors.accent_hover
            } else {
                colors.accent
            },
            Color32::TRANSPARENT,
            colors.on_accent,
        ),
        ButtonKind::Secondary => (flat, colors.border_strong, colors.text),
        ButtonKind::Quiet if hovered => (flat, Color32::TRANSPARENT, colors.text),
        ButtonKind::Quiet => (flat, Color32::TRANSPARENT, colors.text_secondary),
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(RADIUS_SM),
        fill,
        Stroke::new(1.0, stroke),
        StrokeKind::Inside,
    );
    if response.has_focus() {
        // Outside the button: a copper ring would vanish on a copper fill.
        ui.painter().rect_stroke(
            rect.expand(1.0),
            CornerRadius::same(RADIUS_SM + 1),
            Stroke::new(1.5, colors.text),
            StrokeKind::Outside,
        );
    }
    let mut left = rect.left() + SPACE_MD;
    if let Some(icon) = icon {
        icons::paint_centered(
            ui.painter(),
            icon,
            pos2(left + 7.0, rect.center().y),
            14.0,
            text_color,
        );
        left += icon_width;
    }
    let top = rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley_with_override_text_color(pos2(left, top), galley, text_color);
    response
}

pub(crate) fn text_button(ui: &mut Ui, label: &str, kind: ButtonKind, enabled: bool) -> Response {
    action_button(ui, label, None, kind, enabled)
}

/// A selectable list row. Draws selection, hover and focus; the caller paints
/// its content into the returned rectangle.
pub(crate) fn list_row(ui: &mut Ui, height: f32, selected: bool, name: &str) -> (Rect, Response) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(RADIUS_SM),
        state_fill(ui, &response, selected, true),
    );
    focus_ring(ui, rect, &response);
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, name));
    (rect, response)
}

/// A text tab with the accent underline, used by the dock.
pub(crate) fn tab(
    ui: &mut Ui,
    label: &str,
    badge: Option<(String, Color32)>,
    on: bool,
) -> Response {
    let colors = app_palette(ui);
    let text = measure(
        ui,
        label,
        if on {
            semibold(TEXT_SMALL)
        } else {
            FontId::proportional(TEXT_SMALL)
        },
    );
    let badge =
        badge.map(|(value, color)| (measure(ui, &value, FontId::monospace(TEXT_META)), color));
    let badge_width = badge.as_ref().map_or(0.0, |(g, _)| g.size().x + 6.0);
    let size = vec2(
        text.size().x + badge_width + 20.0,
        crate::theme::STRIP_HEIGHT - 1.0,
    );
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let color = if on || response.hovered() {
        colors.text
    } else {
        colors.muted
    };
    let mut left = rect.left() + 10.0;
    let mut paint = |galley: Arc<Galley>, color| {
        let top = rect.center().y - galley.size().y / 2.0;
        let width = galley.size().x;
        ui.painter()
            .galley_with_override_text_color(pos2(left, top), galley, color);
        left += width + 6.0;
    };
    paint(text, color);
    if let Some((galley, color)) = badge {
        paint(galley, color);
    }
    if on {
        ui.painter().rect_filled(
            Rect::from_min_max(
                pos2(rect.left() + 10.0, rect.bottom() - 2.0),
                pos2(rect.right() - 10.0, rect.bottom()),
            ),
            CornerRadius::ZERO,
            colors.accent,
        );
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, label));
    focus_ring(ui, rect, &response);
    response
}

/// One choice out of a few, drawn as joined segments.
pub(crate) fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    options: &[(T, &str)],
    current: &mut T,
) -> bool {
    segments(ui, options, current, false)
}

/// The same segments, with the selected one in the accent colour, for choices
/// that decide what a view shows, such as Memory's Flash and RAM.
pub(crate) fn segmented_accent<T: Copy + PartialEq>(
    ui: &mut Ui,
    options: &[(T, &str)],
    current: &mut T,
) -> bool {
    segments(ui, options, current, true)
}

fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    options: &[(T, &str)],
    current: &mut T,
    accent: bool,
) -> bool {
    let colors = app_palette(ui);
    let height = app_metrics(ui).control - 2.0;
    let galleys: Vec<_> = options
        .iter()
        .map(|(_, label)| measure(ui, label, FontId::proportional(TEXT_SMALL)))
        .collect();
    let total: f32 = galleys.iter().map(|g| g.size().x + SPACE_XL_PAD).sum();
    let (outer, whole) = ui.allocate_exact_size(vec2(total, height), Sense::hover());
    ui.painter().rect(
        outer,
        CornerRadius::same(RADIUS_SM),
        colors.sunken,
        Stroke::new(1.0, colors.border),
        StrokeKind::Inside,
    );
    let mut changed = false;
    let mut left = outer.left();
    for ((value, label), galley) in options.iter().zip(galleys) {
        let width = galley.size().x + SPACE_XL_PAD;
        let rect = Rect::from_min_size(pos2(left, outer.top()), vec2(width, height));
        left += width;
        let id = whole.id.with(("segment", label));
        let response = ui.interact(rect, id, Sense::click());
        let on = *current == *value;
        let (fill, text) = if on {
            if accent {
                (colors.accent_soft, colors.accent)
            } else {
                (colors.surface_active, colors.text)
            }
        } else if response.hovered() {
            (colors.surface_hover, colors.text)
        } else {
            (Color32::TRANSPARENT, colors.muted)
        };
        if fill != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(rect.shrink(2.0), CornerRadius::same(RADIUS_XS), fill);
        }
        ui.painter().galley_with_override_text_color(
            rect.center() - galley.size() / 2.0,
            galley,
            text,
        );
        response
            .widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, *label));
        focus_ring(ui, rect, &response);
        if response.clicked() && !on {
            *current = *value;
            changed = true;
        }
    }
    changed
}

const SPACE_XL_PAD: f32 = 24.0;

/// Say what a control is for, to people who cannot see where it stands.
pub(crate) fn name(ui: &Ui, response: &Response, name: &str) {
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_label(name));
}

/// A number that can be typed or dragged.
pub(crate) fn number(ui: &mut Ui, label: &str, value: egui::DragValue<'_>) -> Response {
    let response = ui.add(value);
    name(ui, &response, label);
    response
}

/// A single-line input at control height with its text centred. The hint is
/// also its name; use [`name`] where the hint is an example.
pub(crate) fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    input(ui, text, hint, width, false)
}

/// The same input with its text hidden.
pub(crate) fn secret_field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    input(ui, text, hint, width, true)
}

fn input(ui: &mut Ui, text: &mut String, hint: &str, width: f32, secret: bool) -> Response {
    let colors = app_palette(ui);
    let height = app_metrics(ui).control - 2.0;
    let response = ui.scope(|ui| {
        // Menus strip borders from their widgets; an input keeps its own.
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, colors.border_strong);
        ui.add(
            TextEdit::singleline(text)
                .password(secret)
                .hint_text(RichText::new(hint).color(colors.muted))
                .desired_width(width)
                .min_size(vec2(0.0, height))
                .margin(egui::Margin::symmetric(10, 4))
                .align(egui::Align2::LEFT_CENTER)
                .font(FontId::proportional(TEXT_SMALL + 0.5)),
        )
    });
    name(ui, &response.inner, hint);
    response.inner
}

/// True when Enter was pressed in a single-line input this frame.
pub(crate) fn submitted(ui: &Ui, response: &Response) -> bool {
    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

/// A status light; always paired with text.
pub(crate) fn led(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.0, color);
}

/// A thin usage gauge for flash or RAM, with the figure always in mono.
pub(crate) fn meter(ui: &mut Ui, label: &str, used: u64, total: u64) -> Response {
    let colors = app_palette(ui);
    let fraction = if total == 0 {
        0.0
    } else {
        used as f32 / total as f32
    };
    let tone = if fraction > 0.92 {
        colors.error
    } else if fraction > 0.80 {
        colors.warning
    } else {
        colors.secondary
    };
    let label = measure(ui, label, FontId::proportional(TEXT_META));
    let value = measure(
        ui,
        &format!("{}%", (fraction * 100.0) as u32), // rounded down, as in the build log
        FontId::monospace(TEXT_META),
    );
    let track_width = 40.0;
    let width = label.size().x + track_width + value.size().x + 12.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    let center = rect.center().y;
    let track = Rect::from_min_size(
        pos2(rect.left() + label.size().x + 6.0, center - 2.0),
        vec2(track_width, 4.0),
    );
    let painter = ui.painter();
    painter.galley_with_override_text_color(
        pos2(rect.left(), center - label.size().y / 2.0),
        label,
        colors.muted,
    );
    painter.rect_filled(track, CornerRadius::same(2), colors.surface_active);
    let filled = vec2(track.width() * fraction.clamp(0.0, 1.0), track.height());
    painter.rect_filled(
        Rect::from_min_size(track.min, filled),
        CornerRadius::same(2),
        tone,
    );
    painter.galley_with_override_text_color(
        pos2(track.right() + 6.0, center - value.size().y / 2.0),
        value,
        colors.text_secondary,
    );
    response.on_hover_text(format!("{used} of {total} bytes"))
}

pub(crate) fn empty_state(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    body: &str,
    action: Option<&str>,
) -> bool {
    let colors = app_palette(ui);
    let mut clicked = false;
    ui.add_space(((ui.available_height() - 130.0) * 0.4).clamp(SPACE_SM, 120.0));
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = SPACE_XS;
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
        icons::paint(ui.painter(), icon, rect, colors.muted);
        ui.add_space(SPACE_XS);
        ui.label(
            RichText::new(title)
                .font(semibold(TEXT_BODY))
                .color(colors.text),
        );
        ui.scope(|ui| {
            ui.set_max_width(ui.available_width().min(380.0));
            ui.label(RichText::new(body).size(TEXT_SMALL).color(colors.muted));
        });
        if let Some(action) = action {
            ui.add_space(SPACE_SM);
            clicked = text_button(ui, action, ButtonKind::Secondary, true).clicked();
        }
    });
    clicked
}

/// Draw `Ctrl+K` style shortcuts as keycaps ending at `right`, and return where
/// they start.
pub(crate) fn keycaps(painter: &Painter, right: Pos2, keys: &str, colors: &Palette) -> f32 {
    let mut x = right.x;
    for key in keys.split('+').rev() {
        let galley = painter.layout_no_wrap(
            key.to_owned(),
            FontId::proportional(TEXT_META),
            colors.text_secondary,
        );
        let width = (galley.size().x + 10.0).max(18.0);
        let rect = Rect::from_min_size(pos2(x - width, right.y - 9.0), vec2(width, 18.0));
        painter.rect(
            rect,
            CornerRadius::same(RADIUS_XS),
            colors.surface_hover,
            Stroke::new(1.0, colors.border_strong),
            StrokeKind::Inside,
        );
        painter.galley(
            rect.center() - galley.size() / 2.0,
            galley,
            colors.text_secondary,
        );
        x -= width + 3.0;
    }
    x + 3.0
}

/// A form line: label and optional help on the left, the control on the right.
pub(crate) fn form_row(ui: &mut Ui, label: &str, help: &str, add_control: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    let label_width = ui.available_width() * 0.62;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_width(label_width);
            ui.spacing_mut().item_spacing.y = 2.0;
            if help.is_empty() {
                ui.add_space(6.0);
            }
            ui.label(RichText::new(label).color(colors.text));
            if !help.is_empty() {
                ui.label(RichText::new(help).size(TEXT_META).color(colors.muted));
            }
        });
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            add_control,
        );
    });
    ui.add_space(SPACE_MD);
}

/// Lay out only the visible rows of a long list. The scroll area measures rows
/// with the spacing of `ui`, so the spacing has to be cleared outside it.
pub(crate) fn virtual_rows(
    ui: &mut Ui,
    area: egui::ScrollArea,
    height: f32,
    count: usize,
    add_rows: impl FnOnce(&mut Ui, std::ops::Range<usize>),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        area.show_rows(ui, height, count, add_rows);
    });
}

/// A recessed block for commands and samples.
pub(crate) fn inset(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    Frame::new()
        .fill(colors.sunken)
        .stroke(Stroke::new(1.0, colors.border))
        .corner_radius(CornerRadius::same(RADIUS_SM))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

/// A drop-down with the same chevron as the rest of the app.
/// `label` says what is chosen, for people who cannot see where it stands.
pub(crate) fn combo(salt: &str, label: &'static str) -> Combo {
    let inner = egui::ComboBox::from_id_salt(salt).icon(|ui, rect, visuals, _open| {
        icons::paint_centered(
            ui.painter(),
            Icon::ChevronDown,
            rect.center(),
            14.0,
            visuals.fg_stroke.color,
        );
    });
    Combo { inner, label }
}

pub(crate) struct Combo {
    inner: egui::ComboBox<'static>,
    label: &'static str,
}

impl Combo {
    pub fn width(mut self, width: f32) -> Self {
        self.inner = self.inner.width(width);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.inner = self.inner.height(height);
        self
    }

    pub fn selected_text(mut self, text: impl Into<egui::WidgetText>) -> Self {
        self.inner = self.inner.selected_text(text);
        self
    }

    pub fn show_ui<R>(
        self,
        ui: &mut Ui,
        choices: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let shown = self.inner.show_ui(ui, choices);
        name(ui, &shown.response, self.label);
        shown
    }
}

/// A titled group inside a panel, separated by space rather than a box.
pub(crate) fn group(ui: &mut Ui, title: &str, add_contents: impl FnOnce(&mut Ui)) {
    let colors = app_palette(ui);
    ui.label(
        RichText::new(title)
            .font(semibold(TEXT_SMALL + 0.5))
            .color(colors.text),
    );
    ui.add_space(SPACE_XS);
    add_contents(ui);
    ui.add_space(SPACE_LG);
}

/// A value slider. Click or drag the track; arrow keys nudge it when focused.
pub(crate) fn slider(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    width: f32,
) -> Response {
    let colors = app_palette(ui);
    let (min, max) = (*range.start(), *range.end());
    let (rect, mut response) = ui.allocate_exact_size(
        vec2(width, app_metrics(ui).control),
        Sense::click_and_drag(),
    );
    let before = *value;
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.has_focus() {
        // Without the filter egui reads the arrow keys as focus movement.
        ui.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        let delta = ui.input(|input| {
            let pressed = |key| input.num_presses(key) as f32;
            pressed(egui::Key::ArrowRight) + pressed(egui::Key::ArrowUp)
                - pressed(egui::Key::ArrowLeft)
                - pressed(egui::Key::ArrowDown)
        });
        *value = (*value + delta * step).clamp(min, max);
    }
    let figure_width = 40.0;
    let track = Rect::from_min_max(
        pos2(rect.left() + 8.0, rect.center().y - 2.0),
        pos2(rect.right() - figure_width, rect.center().y + 2.0),
    );
    if response.dragged() || response.clicked() {
        if let Some(pointer) = response.interact_pointer_pos() {
            let fraction = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
            let raw = min + fraction * (max - min);
            *value = ((raw / step).round() * step).clamp(min, max);
        }
    }
    let fraction = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let x = egui::lerp(track.x_range(), fraction);
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(2), colors.surface_active);
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(x, track.bottom())),
        CornerRadius::same(2),
        colors.accent,
    );
    painter.circle(
        pos2(x, track.center().y),
        if response.hovered() || response.dragged() {
            8.0
        } else {
            7.0
        },
        colors.text,
        Stroke::new(2.0, colors.overlay),
    );
    painter.text(
        rect.right_center(),
        Align2::RIGHT_CENTER,
        if step >= 1.0 {
            format!("{value:.0}")
        } else {
            format!("{value:.1}")
        },
        FontId::monospace(TEXT_SMALL),
        colors.text,
    );
    response.widget_info(|| egui::WidgetInfo::slider(true, f64::from(*value), name));
    focus_ring(ui, rect, &response);
    if before != *value {
        response.mark_changed();
    }
    response
}
