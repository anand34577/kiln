//! Design tokens and the egui style they produce.
//!
//! Chrome is one calm graphite tone, the editor is a darker well cut into it,
//! and hairlines do the separating. Copper marks the one action that matters on
//! a surface; the teal signal colour is reserved for live links (a detected
//! port, an open monitor). Figures and identifiers are monospaced.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Shadow,
    Stroke, Style, TextStyle, Visuals,
};
use kiln_core::{Density, Theme};

// Spacing follows a 4 point grid.
pub(crate) const SPACE_XS: f32 = 4.0;
pub(crate) const SPACE_SM: f32 = 8.0;
pub(crate) const SPACE_MD: f32 = 12.0;
pub(crate) const SPACE_LG: f32 = 16.0;
pub(crate) const SPACE_XL: f32 = 24.0;

pub(crate) const RADIUS_XS: u8 = 3;
pub(crate) const RADIUS_SM: u8 = 5;
pub(crate) const RADIUS_MD: u8 = 7;
pub(crate) const RADIUS_LG: u8 = 10;

/// Below this logical width the header drops to its short form.
pub(crate) const COMPACT_BREAKPOINT: f32 = 1120.0;
/// One header carries the window chrome and the build controls.
pub(crate) const TITLEBAR_HEIGHT: f32 = 44.0;
pub(crate) const RAIL_WIDTH: f32 = 48.0;
/// Tab strips and panel headers share a height so their hairlines line up.
pub(crate) const STRIP_HEIGHT: f32 = 36.0;
pub(crate) const SIDEBAR_WIDTH: f32 = 244.0;
pub(crate) const ASSISTANT_WIDTH: f32 = 340.0;
pub(crate) const DOCK_HEIGHT: f32 = 240.0;
pub(crate) const STATUS_HEIGHT: f32 = 26.0;

/// Type sizes. Three sizes plus one title size carry the whole interface.
pub(crate) const TEXT_TITLE: f32 = 16.0;
pub(crate) const TEXT_BODY: f32 = 13.0;
pub(crate) const TEXT_SMALL: f32 = 12.0;
pub(crate) const TEXT_META: f32 = 11.0;

const SEMIBOLD: &str = "inter-semibold";

/// Real semibold. `RichText::strong` only changes the colour.
pub(crate) fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    /// Deepest chrome: title bar and activity rail.
    pub background: Color32,
    /// Panels that sit beside the editor: sidebar, console, assistant.
    pub surface: Color32,
    /// The editor's own surface, one step lighter than the panels.
    pub canvas: Color32,
    /// Recessed wells: readouts, inputs, log views.
    pub sunken: Color32,
    /// Floating surfaces: modals, palettes, menus.
    pub overlay: Color32,
    pub surface_hover: Color32,
    pub surface_active: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_secondary: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    /// Live-link colour: connected port, running monitor, scope trace.
    pub secondary: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub shadow: Color32,
}

impl Palette {
    pub fn is_dark(self) -> bool {
        self.background.r() < 128
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SyntaxColors {
    pub text: Color32,
    pub comment: Color32,
    pub keyword: Color32,
    pub type_name: Color32,
    pub string: Color32,
    pub number: Color32,
    pub function: Color32,
    pub preprocessor: Color32,
    pub punctuation: Color32,
}

impl Palette {
    /// Plot traces, in a fixed order so a series keeps its colour.
    pub fn series(self, index: usize) -> Color32 {
        let (blue, violet) = if self.is_dark() {
            (
                Color32::from_rgb(0x7f, 0xb0, 0xea),
                Color32::from_rgb(0xb9, 0x9a, 0xe0),
            )
        } else {
            (
                Color32::from_rgb(0x1f, 0x5f, 0xa8),
                Color32::from_rgb(0x74, 0x40, 0xa8),
            )
        };
        let hues = [
            self.secondary,
            self.accent,
            blue,
            violet,
            self.warning,
            self.error,
        ];
        hues[index % hues.len()]
    }
}

/// Row heights and control sizes for the two density settings.
#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    pub row: f32,
    pub control: f32,
    pub gap: f32,
}

pub(crate) fn metrics(density: Density) -> Metrics {
    match density {
        Density::Comfortable => Metrics {
            row: 30.0,
            control: 34.0,
            gap: 8.0,
        },
        Density::Compact => Metrics {
            row: 26.0,
            control: 28.0,
            gap: 6.0,
        },
    }
}

/// A color token written as an RGB hex triplet.
fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

pub(crate) fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Midnight => Palette {
            background: rgb(0x111829),
            surface: rgb(0x172137),
            canvas: rgb(0x0d1423),
            sunken: rgb(0x101a2a),
            overlay: rgb(0x202e46),
            surface_hover: rgb(0x243450),
            surface_active: rgb(0x304667),
            border: rgb(0x293a55),
            border_strong: rgb(0x4c6080),
            text: rgb(0xe1edff),
            text_secondary: rgb(0xb7c8e2),
            muted: rgb(0xa0b4d3),
            accent: rgb(0x87b8ff),
            accent_hover: rgb(0xa5ccff),
            accent_soft: rgb(0x253d60),
            on_accent: rgb(0x101a2a),
            secondary: rgb(0x50c6a4),
            success: rgb(0x64c68c),
            error: rgb(0xff968d),
            ..palette(Theme::Dark)
        },
        Theme::Linen => Palette {
            background: rgb(0xece7dc),
            surface: rgb(0xf6f1e6),
            canvas: rgb(0xfffcf2),
            sunken: rgb(0xfffcf2),
            overlay: rgb(0xfffdf7),
            surface_hover: rgb(0xede4d5),
            surface_active: rgb(0xe3d7c4),
            border: rgb(0xd8cebe),
            border_strong: rgb(0xb4a592),
            text: rgb(0x28241c),
            text_secondary: rgb(0x514737),
            muted: rgb(0x675b48),
            accent: rgb(0x6d4619),
            accent_hover: rgb(0x5f3810),
            accent_soft: rgb(0xf2e2c8),
            secondary: rgb(0x056b56),
            success: rgb(0x126d38),
            warning: rgb(0x815600),
            error: rgb(0xb12b23),
            ..palette(Theme::Light)
        },
        Theme::Dark => Palette {
            background: Color32::from_rgb(0x19, 0x1b, 0x1f),
            surface: Color32::from_rgb(0x1e, 0x20, 0x25),
            canvas: Color32::from_rgb(0x13, 0x14, 0x17),
            sunken: Color32::from_rgb(0x15, 0x17, 0x1a),
            overlay: Color32::from_rgb(0x26, 0x29, 0x2f),
            surface_hover: Color32::from_rgb(0x2a, 0x2d, 0x33),
            surface_active: Color32::from_rgb(0x35, 0x39, 0x41),
            border: Color32::from_rgb(0x2d, 0x30, 0x37),
            border_strong: Color32::from_rgb(0x43, 0x48, 0x52),
            text: Color32::from_rgb(0xe3, 0xe5, 0xe9),
            text_secondary: Color32::from_rgb(0xb1, 0xb6, 0xbf),
            muted: Color32::from_rgb(0x9d, 0xa3, 0xae),
            accent: Color32::from_rgb(0xe5, 0x8f, 0x52),
            accent_hover: Color32::from_rgb(0xf0, 0xa3, 0x6c),
            accent_soft: Color32::from_rgb(0x3a, 0x2a, 0x1f),
            on_accent: Color32::from_rgb(0x1c, 0x10, 0x06),
            secondary: Color32::from_rgb(0x4c, 0xc2, 0xa0),
            success: Color32::from_rgb(0x62, 0xc4, 0x8a),
            warning: Color32::from_rgb(0xe0, 0xae, 0x4a),
            error: Color32::from_rgb(0xfa, 0x7d, 0x74),
            shadow: Color32::from_black_alpha(120),
        },
        Theme::Light => Palette {
            background: Color32::from_rgb(0xec, 0xee, 0xf1),
            surface: Color32::from_rgb(0xf5, 0xf6, 0xf8),
            canvas: Color32::from_rgb(0xff, 0xff, 0xff),
            sunken: Color32::from_rgb(0xff, 0xff, 0xff),
            overlay: Color32::from_rgb(0xff, 0xff, 0xff),
            surface_hover: Color32::from_rgb(0xe6, 0xe8, 0xec),
            surface_active: Color32::from_rgb(0xd8, 0xdb, 0xe1),
            border: Color32::from_rgb(0xd9, 0xdc, 0xe2),
            border_strong: Color32::from_rgb(0xb4, 0xb9, 0xc3),
            text: Color32::from_rgb(0x1b, 0x1d, 0x21),
            text_secondary: Color32::from_rgb(0x47, 0x4c, 0x55),
            muted: Color32::from_rgb(0x5a, 0x60, 0x6b),
            accent: Color32::from_rgb(0xa3, 0x42, 0x07),
            accent_hover: Color32::from_rgb(0x96, 0x3f, 0x0b),
            accent_soft: Color32::from_rgb(0xfb, 0xe9, 0xde),
            on_accent: Color32::WHITE,
            secondary: Color32::from_rgb(0x07, 0x6d, 0x58),
            success: Color32::from_rgb(0x13, 0x6e, 0x39),
            warning: Color32::from_rgb(0x82, 0x57, 0x00),
            error: Color32::from_rgb(0xb3, 0x2d, 0x25),
            shadow: Color32::from_black_alpha(36),
        },
        Theme::HighContrast => Palette {
            background: Color32::BLACK,
            surface: Color32::BLACK,
            canvas: Color32::BLACK,
            sunken: Color32::BLACK,
            overlay: Color32::from_rgb(0x0a, 0x0a, 0x0a),
            surface_hover: Color32::from_rgb(0x1a, 0x1a, 0x1a),
            surface_active: Color32::from_rgb(0x26, 0x26, 0x26),
            border: Color32::WHITE,
            border_strong: Color32::WHITE,
            text: Color32::WHITE,
            text_secondary: Color32::from_rgb(0xed, 0xed, 0xed),
            muted: Color32::from_rgb(0xd6, 0xd6, 0xd6),
            accent: Color32::from_rgb(0xff, 0xc2, 0x4b),
            accent_hover: Color32::from_rgb(0xff, 0xd3, 0x7a),
            accent_soft: Color32::from_rgb(0x33, 0x28, 0x0c),
            on_accent: Color32::BLACK,
            secondary: Color32::from_rgb(0x7d, 0xff, 0xe0),
            success: Color32::from_rgb(0x7c, 0xff, 0x9b),
            warning: Color32::from_rgb(0xff, 0xe0, 0x7a),
            error: Color32::from_rgb(0xff, 0x8b, 0x84),
            shadow: Color32::TRANSPARENT,
        },
    }
}

pub(crate) fn syntax_colors(theme: Theme) -> SyntaxColors {
    match theme {
        Theme::Midnight => SyntaxColors {
            text: rgb(0xd6e4fc),
            comment: rgb(0x91a3c2),
            keyword: rgb(0xb7a8ff),
            type_name: rgb(0x80d7e7),
            string: rgb(0xa8d498),
            number: rgb(0xffb28f),
            function: rgb(0x98c5ff),
            preprocessor: rgb(0xe5a9e3),
            punctuation: rgb(0xa2b5cf),
        },
        Theme::Linen => SyntaxColors {
            text: rgb(0x32281c),
            comment: rgb(0x726657),
            keyword: rgb(0x684595),
            type_name: rgb(0x145e57),
            string: rgb(0x515f1f),
            number: rgb(0x8d411c),
            function: rgb(0x255872),
            preprocessor: rgb(0x8c3869),
            punctuation: rgb(0x665b4b),
        },
        Theme::Dark => SyntaxColors {
            text: Color32::from_rgb(0xc9, 0xcd, 0xd4),
            comment: Color32::from_rgb(0x7d, 0x84, 0x90),
            keyword: Color32::from_rgb(0x7f, 0xb0, 0xea),
            type_name: Color32::from_rgb(0x5c, 0xc4, 0xb0),
            string: Color32::from_rgb(0x9c, 0xc0, 0x7c),
            number: Color32::from_rgb(0xdc, 0xa1, 0x6f),
            function: Color32::from_rgb(0xe0, 0xc9, 0x87),
            preprocessor: Color32::from_rgb(0xb9, 0x9a, 0xe0),
            punctuation: Color32::from_rgb(0x8d, 0x94, 0xa0),
        },
        Theme::Light => SyntaxColors {
            text: Color32::from_rgb(0x24, 0x27, 0x2c),
            comment: Color32::from_rgb(0x69, 0x70, 0x7b),
            keyword: Color32::from_rgb(0x1f, 0x5f, 0xa8),
            type_name: Color32::from_rgb(0x0f, 0x6e, 0x60),
            string: Color32::from_rgb(0x3f, 0x6b, 0x1d),
            number: Color32::from_rgb(0x95, 0x49, 0x0f),
            function: Color32::from_rgb(0x7a, 0x5a, 0x00),
            preprocessor: Color32::from_rgb(0x74, 0x40, 0xa8),
            punctuation: Color32::from_rgb(0x5d, 0x64, 0x6f),
        },
        Theme::HighContrast => SyntaxColors {
            text: Color32::WHITE,
            comment: Color32::from_rgb(0xb8, 0xff, 0xd8),
            keyword: Color32::from_rgb(0x80, 0xd4, 0xff),
            type_name: Color32::from_rgb(0x84, 0xff, 0xea),
            string: Color32::from_rgb(0xff, 0xe0, 0x80),
            number: Color32::from_rgb(0xff, 0xb0, 0x80),
            function: Color32::from_rgb(0xbf, 0xe4, 0xff),
            preprocessor: Color32::from_rgb(0xff, 0xd1, 0x66),
            punctuation: Color32::WHITE,
        },
    }
}

/// The theme currently in force, read from the frame's shared data.
pub(crate) fn active_theme(context: &egui::Context) -> Theme {
    context
        .data(|data| data.get_temp(egui::Id::unique("active-theme")))
        .unwrap_or_default()
}

/// The density currently in force, read from the frame's shared data.
pub(crate) fn active_density(context: &egui::Context) -> Density {
    context
        .data(|data| data.get_temp(egui::Id::unique("active-density")))
        .unwrap_or_default()
}

pub(crate) fn active_metrics(context: &egui::Context) -> Metrics {
    metrics(active_density(context))
}

/// Rename the table with the glyph substitutions, so that shaping finds none and
/// `!=` stays two characters.
fn without_ligatures(font: &[u8]) -> Vec<u8> {
    let mut font = font.to_vec();
    let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
    let names = (0..tables).map(|table| 12 + table * 16);
    if let Some(at) = names.into_iter().find(|at| &font[*at..at + 4] == b"GSUB") {
        font[at..at + 4].copy_from_slice(b"xSUB");
    }
    font
}

/// Load the bundled faces. Once per context: rebuilding the glyph atlas on every
/// theme change made the switch stutter.
pub(crate) fn install_fonts(context: &egui::Context, ligatures: bool) {
    let mut fonts = FontDefinitions::default();
    let inter = include_bytes!("../../../assets/fonts/Inter-Variable.ttf");
    let mono = include_bytes!("../../../assets/fonts/JetBrainsMono-Variable.ttf");
    let weight = |value: f32| FontTweak {
        coords: egui::epaint::text::VariationCoords::new([(b"wght", value)]),
        ..Default::default()
    };
    let faces = [
        ("inter", FontData::from_static(inter).tweak(weight(430.0))),
        (SEMIBOLD, FontData::from_static(inter).tweak(weight(620.0))),
        (
            "jetbrains-mono",
            if ligatures {
                FontData::from_static(mono)
            } else {
                FontData::from_owned(without_ligatures(mono))
            }
            .tweak(weight(400.0)),
        ),
    ];
    for (name, data) in faces {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
    }
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (family, face) in [
        (FontFamily::Proportional, "inter"),
        (FontFamily::Name(SEMIBOLD.into()), SEMIBOLD),
        (FontFamily::Monospace, "jetbrains-mono"),
    ] {
        fonts
            .families
            .entry(family)
            .or_insert_with(|| fallback.clone())
            .insert(0, face.to_owned());
    }
    context.set_fonts(fonts);
}

pub(crate) fn apply_theme(context: &egui::Context, theme: Theme, density: Density) {
    context.data_mut(|data| {
        data.insert_temp(egui::Id::unique("active-theme"), theme);
        data.insert_temp(egui::Id::unique("active-density"), density);
    });
    let colors = palette(theme);
    let metrics = metrics(density);
    let mut visuals = if colors.is_dark() {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = colors.surface;
    visuals.window_fill = colors.overlay;
    visuals.extreme_bg_color = colors.sunken;
    visuals.faint_bg_color = colors.surface_hover;
    visuals.text_edit_bg_color = Some(colors.sunken);
    visuals.selection.bg_fill = if colors.is_dark() {
        colors.accent.gamma_multiply(0.30)
    } else {
        colors.accent.gamma_multiply(0.22)
    };
    visuals.selection.stroke = Stroke::new(1.0, colors.text);
    visuals.hyperlink_color = colors.secondary;
    visuals.warn_fg_color = colors.warning;
    visuals.error_fg_color = colors.error;
    visuals.window_corner_radius = CornerRadius::same(RADIUS_LG);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);
    visuals.window_stroke = Stroke::new(1.0, colors.border_strong);
    visuals.window_shadow = Shadow {
        offset: [0, 16],
        blur: 44,
        spread: 0,
        color: colors.shadow,
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: colors.shadow,
    };

    let corner = CornerRadius::same(RADIUS_SM);
    visuals.widgets.noninteractive.bg_fill = colors.surface;
    visuals.widgets.noninteractive.weak_bg_fill = colors.surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text_secondary);
    visuals.widgets.noninteractive.corner_radius = corner;
    visuals.widgets.inactive.bg_fill = colors.sunken;
    visuals.widgets.inactive.weak_bg_fill = colors.sunken;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, colors.border_strong);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, colors.text_secondary);
    visuals.widgets.inactive.corner_radius = corner;
    visuals.widgets.hovered.bg_fill = colors.surface_hover;
    visuals.widgets.hovered.weak_bg_fill = colors.surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, colors.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.hovered.corner_radius = corner;
    visuals.widgets.active.bg_fill = colors.accent_soft;
    visuals.widgets.active.weak_bg_fill = colors.surface_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, colors.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.active.corner_radius = corner;
    visuals.widgets.open.bg_fill = colors.surface_hover;
    visuals.widgets.open.weak_bg_fill = colors.surface_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, colors.border_strong);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, colors.text);
    visuals.widgets.open.corner_radius = corner;

    let egui_theme = if colors.is_dark() {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    context.set_theme(egui_theme);
    context.set_visuals(visuals);

    let mut style: Style = (*context.style_of(egui_theme)).clone();
    style.spacing.item_spacing = egui::vec2(metrics.gap, metrics.gap);
    style.spacing.button_padding = egui::vec2(12.0, 5.0);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.window_margin = egui::Margin::same(SPACE_MD as i8);
    style.spacing.indent = SPACE_LG;
    style.spacing.interact_size = egui::vec2(28.0, metrics.control);
    style.spacing.extra_text_line_spacing = 1.0;
    let mut scroll = egui::style::ScrollStyle::thin();
    scroll.bar_width = 9.0;
    scroll.floating_allocated_width = 5.0;
    scroll.handle_min_length = 28.0;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.dormant_handle_opacity = 0.32;
    scroll.active_handle_opacity = 0.52;
    scroll.interact_handle_opacity = 0.9;
    style.spacing.scroll = scroll;
    style.spacing.slider_width = 120.0;
    style.interaction.selectable_labels = true;

    style.text_styles.insert(
        TextStyle::Small,
        FontId::new(TEXT_SMALL, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Body,
        FontId::new(TEXT_BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(TEXT_BODY, FontFamily::Proportional),
    );
    style.text_styles.insert(
        TextStyle::Monospace,
        FontId::new(TEXT_SMALL, FontFamily::Monospace),
    );
    style
        .text_styles
        .insert(TextStyle::Heading, semibold(TEXT_TITLE));
    context.set_style_of(egui_theme, style);
    // A theme change repaints the whole window on the next frame instead of
    // waiting for the next input event.
    context.request_repaint();
}

/// Text has to stand out by 4.5 to 1 on every surface, also the ones a row
/// gets while the pointer is over it or it is selected (WCAG AA).
#[test]
fn every_text_color_is_readable_on_every_surface() {
    let light = |color: Color32| {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    };
    for theme in Theme::ALL {
        let p = palette(theme);
        for (name, color) in [
            ("text", p.text),
            ("secondary text", p.text_secondary),
            ("muted", p.muted),
            ("accent", p.accent),
            ("live", p.secondary),
            ("success", p.success),
            ("warning", p.warning),
            ("error", p.error),
        ] {
            for surface in [
                p.background,
                p.surface,
                p.canvas,
                p.sunken,
                p.overlay,
                p.surface_hover,
                p.surface_active,
            ] {
                let (a, b) = (light(color), light(surface));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    ratio >= 4.5,
                    "{theme:?}: {name} on {surface:?} is {ratio:.2}"
                );
            }
        }
    }
}
