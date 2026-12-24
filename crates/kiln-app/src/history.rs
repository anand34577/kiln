use crate::app::KilnApp;
use crate::components::{text_button, ButtonKind};
use crate::theme::{
    palette, semibold, Palette, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY, TEXT_META, TEXT_SMALL,
};
use egui::{pos2, vec2, FontId, Rect, RichText, ScrollArea, Sense, Shape, Stroke};
use kiln_build::BuildResult;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, time::SystemTime};

#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    target: String,
    time: u64,
    flash: Option<u64>,
    ram: Option<u64>,
    /// How long the build took, in milliseconds.
    #[serde(default)]
    duration_ms: u64,
    symbols: BTreeMap<String, u64>,
}
const PATH: &str = ".kiln/history.json";
pub fn read(root: &Path) -> anyhow::Result<Vec<Entry>> {
    let p = root.join(PATH);
    if !p.try_exists()? {
        return Ok(vec![]);
    }
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}

/// The history, starting a new one if the file is damaged. The damaged file is
/// kept, and the second value says that this happened.
pub fn read_or_restart(root: &Path) -> (Vec<Entry>, bool) {
    match read(root) {
        Ok(rows) => (rows, false),
        Err(error) => {
            tracing::warn!(%error, "the build history is damaged");
            let old = root.join(PATH);
            let kept = fs::rename(&old, old.with_file_name("history.damaged.json"));
            (Vec::new(), kept.is_ok())
        }
    }
}
pub fn record(root: &Path, target: String, build: &BuildResult) -> anyhow::Result<()> {
    let map = build
        .artifacts
        .iter()
        .find(|p| p.extension().is_some_and(|x| x == "elf"))
        .and_then(|p| kiln_insight::memory::memory_map(p).ok());
    let mut entry = Entry {
        target,
        time: SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_secs(),
        flash: build.size.flash_used,
        ram: build.size.ram_used,
        duration_ms: u64::try_from(build.duration.as_millis()).unwrap_or(u64::MAX),
        symbols: BTreeMap::new(),
    };
    if let Some(m) = map {
        entry.flash.get_or_insert(m.flash);
        entry.ram.get_or_insert(m.ram);
        for item in m.items {
            *entry
                .symbols
                .entry(format!("{:?} · {}", item.area, item.name))
                .or_default() += item.size;
        }
    }
    if entry.flash.is_none() && entry.ram.is_none() {
        return Ok(());
    }
    let (mut rows, _) = read_or_restart(root);
    rows.insert(0, entry);
    rows.truncate(30);
    fs::create_dir_all(root.join(".kiln"))?;
    let path = root.join(PATH);
    let mut out = tempfile::NamedTempFile::new_in(root.join(".kiln"))?;
    serde_json::to_writer(&mut out, &rows)?;
    out.persist(path)?;
    Ok(())
}
// Numeric fields only. A project can supply arbitrary target and symbol names.
fn measurements(rows: &[&Entry]) -> String {
    let mut text = String::from("Unix seconds\tFlash bytes\tRAM bytes\tBuild ms\n");
    let cell = |v: Option<u64>| v.map(|n| n.to_string()).unwrap_or_default();
    for row in rows {
        text.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            row.time,
            cell(row.flash),
            cell(row.ram),
            cell((row.duration_ms != 0).then_some(row.duration_ms))
        ));
    }
    text
}

fn delta(now: Option<u64>, before: Option<u64>) -> String {
    match (now, before) {
        (Some(n), Some(b)) => format!("{} ({:+})", size_text(n), i128::from(n) - i128::from(b)),
        (Some(n), None) => size_text(n),
        _ => "—".into(),
    }
}
fn changes(a: &Entry, b: &Entry) -> Vec<(i128, String)> {
    let mut diffs = BTreeMap::<_, i128>::new();
    for (key, n) in &a.symbols {
        diffs.insert(key, i128::from(*n));
    }
    for (key, n) in &b.symbols {
        *diffs.entry(key).or_default() -= i128::from(*n);
    }
    let mut rows: Vec<_> = diffs
        .into_iter()
        .filter(|(_, n)| *n != 0)
        .map(|(k, n)| (n, k.clone()))
        .collect();
    rows.sort_by_key(|(n, _)| -n.abs());
    rows
}

/// Bytes as a person reads them: 924 B, 31.5 kB.
fn size_text(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} kB", bytes as f64 / 1024.0)
    }
}

/// A size for a chart, from a value that may be fractional.
fn bytes_shown(value: f64) -> String {
    size_text(value.max(0.0).round() as u64)
}

fn seconds_text(seconds: f64) -> String {
    if seconds >= 10.0 {
        format!("{seconds:.0} s")
    } else {
        format!("{seconds:.1} s")
    }
}

/// The points of a line through `values`, first at the left.
fn points(values: &[f64], rect: Rect) -> Vec<egui::Pos2> {
    if values.is_empty() {
        return Vec::new();
    }
    let low = values.iter().copied().fold(f64::INFINITY, f64::min);
    let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (high - low).max(1.0);
    let step = if values.len() > 1 {
        rect.width() / (values.len() - 1) as f32
    } else {
        0.0
    };
    values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = rect.left() + step * index as f32;
            let y = rect.bottom() - rect.height() * ((value - low) / span) as f32;
            pos2(x, y.clamp(rect.top(), rect.bottom()))
        })
        .collect()
}

impl KilnApp {
    /// How much the last build changed flash and RAM, against the build before
    /// it for the same target. Negative means smaller.
    pub(crate) fn last_size_change(&self, target: &str) -> (Option<i128>, Option<i128>) {
        let mut rows = self.history.iter().filter(|entry| entry.target == target);
        let (Some(now), Some(before)) = (rows.next(), rows.next()) else {
            return (None, None);
        };
        (
            now.flash
                .zip(before.flash)
                .map(|(a, b)| i128::from(a) - i128::from(b)),
            now.ram
                .zip(before.ram)
                .map(|(a, b)| i128::from(a) - i128::from(b)),
        )
    }

    pub(crate) fn history_panel(&self, ui: &mut egui::Ui) {
        let colors = palette(self.settings.theme);
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ScrollArea::vertical().show(ui, |ui| {
                    if self.history.is_empty() {
                        ui.label(
                            RichText::new("Verify a project to record what it costs in flash and RAM.")
                                .size(TEXT_SMALL)
                                .color(colors.muted),
                        );
                        return;
                    }
                    // Oldest at the left, so the line reads left to right in time.
                    let key = ui
                        .make_persistent_id(("history-target", self.project.as_ref().map(|p| p.root())));
                    let targets: std::collections::BTreeSet<_> =
                        self.history.iter().map(|r| r.target.as_str()).collect();
                    let mut target = ui
                        .data(|d| d.get_temp::<String>(key))
                        .filter(|id| targets.contains(id.as_str()))
                        .unwrap_or_else(|| self.history[0].target.clone());
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        ui.label(
                            RichText::new("Build trends")
                                .font(semibold(TEXT_BODY))
                                .color(colors.text),
                        );
                        crate::components::combo("trend-target", "Board")
                            .selected_text(&target)
                            .show_ui(ui, |ui| {
                                for id in targets {
                                    ui.selectable_value(&mut target, id.to_owned(), id);
                                }
                            });
                    });
                    ui.data_mut(|d| d.insert_temp(key, target.clone()));
                    let oldest_first: Vec<&Entry> = self
                        .history
                        .iter()
                        .rev()
                        .filter(|r| r.target == target)
                        .collect();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = SPACE_SM;
                        ui.label(
                            RichText::new(format!(
                                "{} recorded · oldest to newest",
                                oldest_first.len()
                            ))
                            .size(TEXT_SMALL)
                            .color(colors.text_secondary),
                        );
                        if text_button(ui, "Copy measurements", ButtonKind::Quiet, true)
                            .on_hover_text(
                                "Paste timestamps, flash, RAM and build times into a spreadsheet. Excludes paths and symbols.",
                            )
                            .clicked()
                        {
                            ui.ctx().copy_text(measurements(&oldest_first));
                        }
                    });
            let flash: Vec<f64> = oldest_first
                .iter()
                .filter_map(|entry| entry.flash)
                .map(|bytes| bytes as f64)
                .collect();
            let ram: Vec<f64> = oldest_first
                .iter()
                .filter_map(|entry| entry.ram)
                .map(|bytes| bytes as f64)
                .collect();
            let spent: Vec<f64> = oldest_first
                .iter()
                .map(|entry| entry.duration_ms as f64 / 1000.0)
                .filter(|seconds| *seconds > 0.0)
                .collect();
            trend(ui, &colors, "Flash", &flash, bytes_shown);
            trend(ui, &colors, "RAM", &ram, bytes_shown);
            trend(ui, &colors, "Build time", &spent, seconds_text);
            ui.add_space(SPACE_XS);
            ui.label(
                RichText::new("Newest first · sizes in bytes since the build before for that target")
                    .size(TEXT_META)
                    .color(colors.muted),
            );
            ui.add_space(SPACE_XS);
            for (index, entry) in self.history.iter().enumerate().filter(|(_,row)|row.target==target) {
                let previous = self.history[index + 1..]
                    .iter()
                    .find(|other| other.target == entry.target);
                let minutes = SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    .saturating_sub(entry.time)
                    / 60;
                let when = if minutes < 1 {
                    "just now".to_owned()
                } else if minutes < 60 {
                    format!("{minutes} min ago")
                } else {
                    format!("{} h ago", minutes / 60)
                };
                let took = if entry.duration_ms > 0 {
                    format!(" · {}", seconds_text(entry.duration_ms as f64 / 1000.0))
                } else {
                    String::new()
                };
                let title = format!(
                    "{when}    {}    Flash {}    RAM {}{took}",
                    entry.target,
                    delta(entry.flash, previous.and_then(|other| other.flash)),
                    delta(entry.ram, previous.and_then(|other| other.ram)),
                );
                ui.push_id(index, |ui| {
                    egui::CollapsingHeader::new(RichText::new(title).size(TEXT_SMALL))
                        .id_salt(("history", index))
                        .show(ui, |ui| {
                            let Some(previous) = previous
                                .filter(|other| !other.symbols.is_empty() && !entry.symbols.is_empty())
                            else {
                                ui.label(
                                    RichText::new(
                                        "Comparing what grew needs two builds with symbol sizes for this target.",
                                    )
                                    .size(TEXT_META)
                                    .color(colors.muted),
                                );
                                return;
                            };
                            let rows = changes(entry, previous);
                            if rows.is_empty() {
                                ui.label(
                                    RichText::new("No symbol changed size.")
                                        .size(TEXT_META)
                                        .color(colors.muted),
                                );
                            }
                            for (change, name) in rows.iter().take(30) {
                                let tone = if *change > 0 {
                                    colors.warning
                                } else {
                                    colors.success
                                };
                                ui.label(
                                    RichText::new(format!("{change:+8} B    {name}"))
                                        .font(FontId::monospace(TEXT_META))
                                        .color(tone),
                                );
                            }
                        });
                });
            }
        });
        });
    }
}

/// A line through one number per build, with the change from the first written
/// beside its name. Hovering shows the value at that point.
fn trend(
    ui: &mut egui::Ui,
    colors: &Palette,
    label: &str,
    values: &[f64],
    shown: fn(f64) -> String,
) {
    let Some(last) = values.last().copied() else {
        return;
    };
    ui.horizontal(|ui| {
        ui.add_space(SPACE_XS);
        ui.label(
            RichText::new(label)
                .font(semibold(TEXT_META))
                .color(colors.text_secondary),
        );
        ui.label(
            RichText::new(shown(last))
                .font(FontId::monospace(TEXT_META))
                .color(colors.text),
        );
        if values.len() > 1 {
            let change = last - values[0];
            let tone = if change > 0.0 {
                colors.warning
            } else if change < 0.0 {
                colors.success
            } else {
                colors.muted
            };
            ui.label(
                RichText::new(format!(
                    "{} since the first of {}",
                    if change == 0.0 {
                        "no change".to_owned()
                    } else {
                        format!(
                            "{}{}",
                            if change > 0.0 { "+" } else { "−" },
                            shown(change.abs())
                        )
                    },
                    values.len()
                ))
                .size(TEXT_META)
                .color(tone),
            );
        }
    });
    let (rect, response) = ui.allocate_exact_size(
        vec2(ui.available_width(), 30.0).max(vec2(40.0, 30.0)),
        Sense::hover(),
    );
    let rect = Rect::from_min_max(rect.min, rect.max - vec2(0.0, 2.0));
    ui.painter().rect_filled(rect, 4.0, colors.sunken);
    let line = points(values, rect.shrink2(vec2(0.0, 4.0)));
    if line.len() > 1 {
        // The area under the line, so a rise is visible at a glance.
        let mut area = line.clone();
        area.push(pos2(rect.right(), rect.bottom()));
        area.push(pos2(rect.left(), rect.bottom()));
        ui.painter().add(Shape::convex_polygon(
            area,
            colors.accent.gamma_multiply(0.14),
            Stroke::NONE,
        ));
        ui.painter()
            .add(Shape::line(line.clone(), Stroke::new(1.4, colors.accent)));
    }
    if let Some(point) = line.last() {
        ui.painter().circle_filled(*point, 2.6, colors.accent);
    }
    // The nearest build under the pointer, in words.
    if let Some(pointer) = response.hover_pos() {
        if line.len() > 1 {
            let step = rect.width() / (line.len() - 1) as f32;
            let index = (((pointer.x - rect.left()) / step).round() as usize).min(line.len() - 1);
            ui.painter().line_segment(
                [
                    pos2(line[index].x, rect.top()),
                    pos2(line[index].x, rect.bottom()),
                ],
                Stroke::new(1.0, colors.border_strong),
            );
            response.on_hover_text(format!(
                "{} · build {} of {}",
                shown(values[index]),
                index + 1,
                values.len()
            ));
        }
    }
    ui.add_space(SPACE_SM);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(flash: Option<u64>) -> BuildResult {
        BuildResult {
            success: true,
            output: String::new(),
            diagnostics: Vec::new(),
            artifacts: Vec::new(),
            build_dir: std::path::PathBuf::new(),
            duration: std::time::Duration::from_millis(1500),
            size: kiln_build::SizeReport {
                flash_used: flash,
                flash_total: Some(32256),
                ram_used: Some(9),
                ram_total: Some(2048),
            },
        }
    }

    fn entry(flash: u64, symbols: &[(&str, u64)]) -> Entry {
        Entry {
            target: "uno".into(),
            time: 0,
            flash: Some(flash),
            ram: None,
            duration_ms: 1500,
            symbols: symbols
                .iter()
                .map(|(key, size)| ((*key).to_owned(), *size))
                .collect(),
        }
    }

    #[test]
    fn clipboard_omits_names_and_preserves_unknowns() {
        let mut sample = entry(112, &[("private", 10)]);
        sample.target = "=formula".into();
        assert_eq!(
            measurements(&[&sample]),
            "Unix seconds\tFlash bytes\tRAM bytes\tBuild ms\n0\t112\t\t1500\n"
        );
    }

    #[test]
    fn growth_and_removals() {
        assert_eq!(
            changes(&entry(4, &[("a", 4)]), &entry(7, &[("b", 7)])),
            vec![(-7, "b".into()), (4, "a".into())]
        );
        assert_eq!(delta(Some(3), Some(8)), "3 B (-5)");
    }

    #[test]
    fn a_damaged_history_is_kept_aside_and_a_new_one_starts() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join(".kiln")).unwrap();
        fs::write(root.join(PATH), "[{broken").unwrap();
        record(root, "arduino:avr:uno".into(), &build(Some(924))).unwrap();
        assert_eq!(read(root).unwrap().len(), 1);
        let kept = root.join(PATH).with_file_name("history.damaged.json");
        assert_eq!(fs::read_to_string(kept).unwrap(), "[{broken");
    }

    #[test]
    fn a_recorded_build_keeps_its_time_and_size() {
        let directory = tempfile::tempdir().unwrap();
        record(
            directory.path(),
            "arduino:avr:uno".into(),
            &build(Some(924)),
        )
        .unwrap();
        let rows = read(directory.path()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].flash, Some(924));
        assert_eq!(rows[0].duration_ms, 1500);
        assert!(rows[0].time > 0);
    }

    #[test]
    fn a_line_rises_with_its_values() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 20.0));
        let line = points(&[1.0, 2.0, 3.0], rect);
        assert_eq!(line.len(), 3);
        assert_eq!(line[0].x, 0.0);
        assert_eq!(line[2].x, 100.0);
        // More is higher, so less y.
        assert!(line[0].y > line[2].y);
        assert_eq!(line[0].y, rect.bottom());
        assert_eq!(line[2].y, rect.top());
    }

    #[test]
    fn a_flat_line_sits_in_the_middle_of_its_band() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(10.0, 20.0));
        let line = points(&[5.0, 5.0], rect);
        assert!(line.iter().all(|point| point.y == rect.bottom()));
    }

    #[test]
    fn sizes_read_as_bytes_or_kilobytes() {
        assert_eq!(size_text(924), "924 B");
        assert_eq!(size_text(32_256), "31.5 kB");
        assert_eq!(seconds_text(1.5), "1.5 s");
        assert_eq!(seconds_text(12.4), "12 s");
    }
}
