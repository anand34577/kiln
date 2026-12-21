//! The icon set, drawn as strokes so it stays crisp at every scale factor.

use egui::{pos2, vec2, Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Icon {
    Packages,
    Libraries,
    Plugin,
    Assistant,
    Explorer,
    Outline,
    Pins,
    Boards,
    Serial,
    Plotter,
    Utilities,
    Settings,
    Upload,
    Save,
    Search,
    Close,
    Refresh,
    Folder,
    File,
    Warning,
    Check,
    Terminal,
    Plus,
    Minus,
    Branch,
    Debug,
    Play,
    Pause,
    StepOver,
    StepInto,
    StepOut,
    Undo,
    Redo,
    PanelLeft,
    PanelBottom,
    PanelRight,
    Stop,
    Copy,
    ChevronDown,
    ChevronRight,
    ArrowUp,
    ArrowDown,
}

pub(crate) fn paint(painter: &Painter, icon: Icon, rect: Rect, color: Color32) {
    let rect = rect.shrink(rect.width() * 0.03);
    let stroke = Stroke::new((rect.width() / 12.0).clamp(1.2, 1.9), color);
    let thin = Stroke::new((stroke.width * 0.8).max(1.0), color);
    let corner = CornerRadius::same((rect.width() * 0.12) as u8);
    let point = |x: f32, y: f32| {
        pos2(
            rect.left() + rect.width() * x,
            rect.top() + rect.height() * y,
        )
    };
    let line = |points: Vec<Pos2>| {
        painter.add(Shape::line(points, stroke));
    };
    match icon {
        Icon::Plugin => {
            line(vec![
                point(0.22, 0.23),
                point(0.40, 0.23),
                point(0.40, 0.11),
                point(0.60, 0.11),
                point(0.60, 0.23),
                point(0.79, 0.23),
                point(0.79, 0.43),
                point(0.89, 0.43),
                point(0.89, 0.61),
                point(0.79, 0.61),
                point(0.79, 0.80),
                point(0.22, 0.80),
                point(0.22, 0.61),
                point(0.10, 0.61),
                point(0.10, 0.43),
                point(0.22, 0.43),
                point(0.22, 0.23),
            ]);
        }
        Icon::Libraries => {
            for x in [0.16, 0.39] {
                painter.rect_stroke(
                    Rect::from_min_max(point(x, 0.19), point(x + 0.18, 0.8)),
                    corner,
                    stroke,
                    StrokeKind::Inside,
                );
            }
            line(vec![
                point(0.66, 0.23),
                point(0.88, 0.78),
                point(0.74, 0.82),
                point(0.53, 0.28),
                point(0.66, 0.23),
            ]);
        }
        Icon::Assistant => {
            line(vec![
                point(0.50, 0.10),
                point(0.61, 0.39),
                point(0.90, 0.50),
                point(0.61, 0.61),
                point(0.50, 0.90),
                point(0.39, 0.61),
                point(0.10, 0.50),
                point(0.39, 0.39),
                point(0.50, 0.10),
            ]);
        }
        Icon::Explorer | Icon::Folder => {
            line(vec![
                point(0.12, 0.32),
                point(0.40, 0.32),
                point(0.48, 0.42),
                point(0.88, 0.42),
                point(0.88, 0.80),
                point(0.12, 0.80),
                point(0.12, 0.32),
            ]);
        }
        Icon::Boards => {
            // A DIP package: body plus three pins per side.
            painter.rect_stroke(
                Rect::from_min_max(point(0.29, 0.29), point(0.71, 0.71)),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Inside,
            );
            for y in [0.40, 0.50, 0.60] {
                painter.line_segment([point(0.12, y), point(0.29, y)], thin);
                painter.line_segment([point(0.71, y), point(0.88, y)], thin);
            }
        }
        Icon::Serial | Icon::Terminal => {
            painter.rect_stroke(
                Rect::from_min_max(point(0.10, 0.20), point(0.90, 0.80)),
                corner,
                stroke,
                StrokeKind::Inside,
            );
            line(vec![
                point(0.25, 0.38),
                point(0.38, 0.50),
                point(0.25, 0.62),
            ]);
            painter.line_segment([point(0.48, 0.66), point(0.68, 0.66)], thin);
        }
        Icon::Outline => {
            for (y, left) in [(0.24, 0.16), (0.41, 0.36), (0.59, 0.36), (0.76, 0.16)] {
                painter.line_segment([point(left, y), point(0.86, y)], stroke);
            }
        }
        Icon::Pins => {
            // Two header rows with a trace joining a pair of pins.
            for y in [0.20, 0.50, 0.80] {
                for x in [0.24, 0.76] {
                    painter.circle_stroke(point(x, y), rect.width() * 0.085, thin);
                }
            }
            line(vec![
                point(0.34, 0.50),
                point(0.50, 0.50),
                point(0.50, 0.20),
                point(0.66, 0.20),
            ]);
        }
        Icon::Plotter => {
            painter.line_segment([point(0.14, 0.16), point(0.14, 0.84)], thin);
            painter.line_segment([point(0.14, 0.84), point(0.88, 0.84)], thin);
            line(vec![
                point(0.23, 0.66),
                point(0.38, 0.50),
                point(0.52, 0.59),
                point(0.72, 0.29),
                point(0.84, 0.37),
            ]);
        }
        Icon::Utilities => {
            for (y, knob) in [(0.28, 0.64), (0.50, 0.38), (0.72, 0.58)] {
                painter.line_segment([point(0.15, y), point(0.85, y)], thin);
                painter.circle_filled(point(knob, y), rect.width() * 0.075, color);
            }
        }
        Icon::Settings => {
            // An eight-tooth gear: ring, teeth, and the shaft opening.
            painter.circle_stroke(rect.center(), rect.width() * 0.26, stroke);
            for index in 0..8 {
                let angle = std::f32::consts::TAU * index as f32 / 8.0;
                let inner = rect.center() + vec2(angle.cos(), angle.sin()) * rect.width() * 0.28;
                let outer = rect.center() + vec2(angle.cos(), angle.sin()) * rect.width() * 0.42;
                painter.line_segment([inner, outer], stroke);
            }
            painter.circle_stroke(rect.center(), rect.width() * 0.08, thin);
        }
        Icon::Upload => {
            painter.line_segment([point(0.50, 0.14), point(0.50, 0.62)], stroke);
            line(vec![
                point(0.28, 0.36),
                point(0.50, 0.14),
                point(0.72, 0.36),
            ]);
            line(vec![
                point(0.16, 0.62),
                point(0.16, 0.84),
                point(0.84, 0.84),
                point(0.84, 0.62),
            ]);
        }
        Icon::Save => {
            // A diskette: the only shape that still reads as "save" at 13 px.
            line(vec![
                point(0.16, 0.16),
                point(0.70, 0.16),
                point(0.84, 0.30),
                point(0.84, 0.84),
                point(0.16, 0.84),
                point(0.16, 0.16),
            ]);
            painter.rect_stroke(
                Rect::from_min_max(point(0.34, 0.16), point(0.66, 0.42)),
                CornerRadius::same(1),
                thin,
                StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(point(0.30, 0.56), point(0.70, 0.84)),
                CornerRadius::same(1),
                thin,
                StrokeKind::Inside,
            );
        }
        Icon::Search => {
            painter.circle_stroke(point(0.42, 0.42), rect.width() * 0.27, stroke);
            painter.line_segment([point(0.62, 0.62), point(0.86, 0.86)], stroke);
        }
        Icon::Close => {
            painter.line_segment([point(0.24, 0.24), point(0.76, 0.76)], stroke);
            painter.line_segment([point(0.76, 0.24), point(0.24, 0.76)], stroke);
        }
        Icon::Refresh => {
            let radius = rect.width() * 0.33;
            let start = -0.35;
            let sweep = std::f32::consts::TAU * 0.78;
            let mut points = Vec::new();
            for index in 0..=40 {
                let angle = start + sweep * index as f32 / 40.0;
                points.push(rect.center() + vec2(angle.cos(), angle.sin()) * radius);
            }
            painter.add(Shape::line(points, stroke));
            let tip = rect.center() + vec2(start.cos(), start.sin()) * radius;
            let tangent = vec2(-start.sin(), start.cos());
            let outward = vec2(start.cos(), start.sin());
            let wing = rect.width() * 0.20;
            painter.add(Shape::convex_polygon(
                vec![
                    tip + outward * wing * 0.9,
                    tip - tangent * wing,
                    tip + tangent * wing,
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::File => {
            line(vec![
                point(0.25, 0.12),
                point(0.62, 0.12),
                point(0.78, 0.30),
                point(0.78, 0.88),
                point(0.25, 0.88),
                point(0.25, 0.12),
            ]);
            line(vec![
                point(0.60, 0.13),
                point(0.60, 0.31),
                point(0.78, 0.31),
            ]);
        }
        Icon::Warning => {
            line(vec![
                point(0.50, 0.12),
                point(0.91, 0.84),
                point(0.09, 0.84),
                point(0.50, 0.12),
            ]);
            painter.line_segment([point(0.50, 0.38), point(0.50, 0.61)], stroke);
            painter.circle_filled(point(0.50, 0.72), stroke.width * 0.75, color);
        }
        Icon::Check => {
            line(vec![
                point(0.18, 0.52),
                point(0.42, 0.76),
                point(0.84, 0.25),
            ]);
        }
        Icon::Plus => {
            painter.line_segment([point(0.50, 0.22), point(0.50, 0.78)], stroke);
            painter.line_segment([point(0.22, 0.50), point(0.78, 0.50)], stroke);
        }
        Icon::Minus => {
            painter.line_segment([point(0.22, 0.50), point(0.78, 0.50)], stroke);
        }
        Icon::Branch => {
            let ring = rect.width() * 0.10;
            for (x, y) in [(0.28, 0.18), (0.28, 0.82), (0.74, 0.30)] {
                painter.circle_stroke(point(x, y), ring, stroke);
            }
            painter.line_segment([point(0.28, 0.28), point(0.28, 0.72)], stroke);
            line(vec![
                point(0.74, 0.40),
                point(0.72, 0.50),
                point(0.62, 0.56),
                point(0.28, 0.60),
            ]);
        }
        // A probe's crosshair on a dot: the program, caught.
        Icon::Debug => {
            painter.circle_stroke(point(0.5, 0.5), rect.width() * 0.30, stroke);
            painter.circle_filled(point(0.5, 0.5), rect.width() * 0.10, color);
            for (from, to) in [
                ((0.50, 0.06), (0.50, 0.24)),
                ((0.50, 0.76), (0.50, 0.94)),
                ((0.06, 0.50), (0.24, 0.50)),
                ((0.76, 0.50), (0.94, 0.50)),
            ] {
                painter.line_segment([point(from.0, from.1), point(to.0, to.1)], stroke);
            }
        }
        Icon::Play => {
            painter.add(Shape::convex_polygon(
                vec![point(0.26, 0.16), point(0.84, 0.50), point(0.26, 0.84)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for left in [0.24, 0.58] {
                painter.rect_filled(
                    Rect::from_min_max(point(left, 0.18), point(left + 0.18, 0.82)),
                    CornerRadius::same(1),
                    color,
                );
            }
        }
        Icon::StepOver => {
            line(vec![
                point(0.08, 0.58),
                point(0.16, 0.32),
                point(0.42, 0.18),
                point(0.68, 0.24),
                point(0.86, 0.50),
            ]);
            line(vec![
                point(0.90, 0.24),
                point(0.88, 0.54),
                point(0.60, 0.50),
            ]);
            painter.circle_filled(point(0.48, 0.80), rect.width() * 0.10, color);
        }
        Icon::StepInto | Icon::StepOut => {
            let (tip, tail, side) = if icon == Icon::StepInto {
                (0.60, 0.06, 0.36)
            } else {
                (0.06, 0.60, 0.30)
            };
            painter.line_segment([point(0.50, tail), point(0.50, tip)], stroke);
            line(vec![point(0.26, side), point(0.50, tip), point(0.74, side)]);
            painter.circle_filled(point(0.50, 0.84), rect.width() * 0.10, color);
        }
        Icon::Packages => {
            line(vec![
                point(0.5, 0.06),
                point(0.91, 0.27),
                point(0.91, 0.72),
                point(0.5, 0.94),
                point(0.09, 0.72),
                point(0.09, 0.27),
                point(0.5, 0.06),
            ]);
            line(vec![point(0.09, 0.27), point(0.5, 0.49), point(0.91, 0.27)]);
            line(vec![point(0.5, 0.49), point(0.5, 0.94)]);
        }
        Icon::Undo | Icon::Redo => {
            let at = |x: f32, y| point(if icon == Icon::Undo { x } else { 1. - x }, y);
            line(vec![at(0.34, 0.12), at(0.08, 0.36), at(0.34, 0.60)]);
            line(vec![
                at(0.08, 0.36),
                at(0.60, 0.36),
                at(0.80, 0.44),
                at(0.90, 0.62),
                at(0.90, 0.88),
            ]);
        }
        Icon::PanelRight => {
            painter.rect_stroke(
                Rect::from_min_max(point(0.14, 0.18), point(0.86, 0.82)),
                corner,
                thin,
                StrokeKind::Inside,
            );
            painter.line_segment([point(0.62, 0.18), point(0.62, 0.82)], stroke);
        }
        Icon::Stop => {
            painter.rect_filled(
                Rect::from_min_max(point(0.24, 0.24), point(0.76, 0.76)),
                CornerRadius::same(2),
                color,
            );
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_min_max(point(0.34, 0.34), point(0.86, 0.86)),
                corner,
                stroke,
                StrokeKind::Inside,
            );
            line(vec![
                point(0.24, 0.66),
                point(0.16, 0.66),
                point(0.16, 0.16),
                point(0.66, 0.16),
                point(0.66, 0.24),
            ]);
        }
        Icon::ChevronDown => line(vec![
            point(0.24, 0.38),
            point(0.50, 0.64),
            point(0.76, 0.38),
        ]),
        Icon::ChevronRight => line(vec![
            point(0.38, 0.24),
            point(0.64, 0.50),
            point(0.38, 0.76),
        ]),
        Icon::ArrowUp | Icon::ArrowDown => {
            let at = |x, y: f32| point(x, if icon == Icon::ArrowUp { y } else { 1.0 - y });
            painter.line_segment([at(0.50, 0.16), at(0.50, 0.84)], stroke);
            line(vec![at(0.26, 0.40), at(0.50, 0.16), at(0.74, 0.40)]);
        }
        Icon::PanelLeft => {
            painter.rect_stroke(
                Rect::from_min_max(point(0.14, 0.18), point(0.86, 0.82)),
                corner,
                thin,
                StrokeKind::Inside,
            );
            painter.line_segment([point(0.38, 0.18), point(0.38, 0.82)], stroke);
        }
        Icon::PanelBottom => {
            painter.rect_stroke(
                Rect::from_min_max(point(0.14, 0.18), point(0.86, 0.82)),
                corner,
                thin,
                StrokeKind::Inside,
            );
            painter.line_segment([point(0.14, 0.62), point(0.86, 0.62)], stroke);
        }
    }
}

pub(crate) fn paint_centered(
    painter: &Painter,
    icon: Icon,
    center: Pos2,
    size: f32,
    color: Color32,
) {
    paint(
        painter,
        icon,
        Rect::from_center_size(center, vec2(size, size)),
        color,
    );
}
