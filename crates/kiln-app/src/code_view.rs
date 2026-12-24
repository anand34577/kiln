//! The laid-out text of the open file. Every line is coloured and shaped on its
//! own and kept, so a frame costs almost nothing and a key press costs one line
//! however long the file is. Folded lines stay in the text at no height.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

use egui::{
    epaint::text::{FontsView, Row, RowVisuals},
    text::{LayoutJob, LayoutSection, TextFormat},
    FontId, Galley, Vec2,
};
use kiln_core::Theme;

use crate::{
    syntax::{highlight_cpp, highlight_ini, Language},
    theme::SyntaxColors,
};

/// Beyond this a file is generated or data, and is shown in one colour.
const MAX_HIGHLIGHT_BYTES: usize = 4_000_000;

#[derive(PartialEq)]
struct Key {
    font: FontId,
    theme: Theme,
    language: Language,
    pixels_per_point: f32,
    path: PathBuf,
}

struct Line {
    galley: Arc<Galley>,
    /// Whether the line starts inside a block comment, and ends in one.
    inside: (bool, bool),
}

#[derive(Default)]
pub(crate) struct CodeView {
    key: Option<Key>,
    /// Laid out every frame. A new one means the fonts were loaded again, and
    /// everything laid out before points at glyphs that are gone.
    probe: Option<Arc<Galley>>,
    lines: Vec<Line>,
    galley: Option<Arc<Galley>>,
    /// Blocks that can be folded: the line of `{` and the line of `}`.
    blocks: BTreeMap<usize, usize>,
    folded: BTreeSet<usize>,
    /// What was folded in files that are not shown now.
    elsewhere: HashMap<PathBuf, BTreeSet<usize>>,
    refolded: bool,
}

/// How a file is drawn.
pub(crate) struct Style<'a> {
    pub path: &'a Path,
    pub font: &'a FontId,
    pub theme: Theme,
    pub colors: SyntaxColors,
}

impl CodeView {
    pub fn layout(&mut self, fonts: &mut FontsView<'_>, text: &str, style: &Style) -> Arc<Galley> {
        let probe = LayoutJob::simple_singleline("0".into(), style.font.clone(), style.colors.text);
        let probe = fonts.layout_job(probe);
        let key = Key {
            font: style.font.clone(),
            theme: style.theme,
            language: Language::of(style.path),
            pixels_per_point: probe.pixels_per_point,
            path: style.path.to_owned(),
        };
        let same_fonts = self
            .probe
            .as_ref()
            .is_some_and(|old| Arc::ptr_eq(old, &probe));
        if !same_fonts || self.key.as_ref() != Some(&key) {
            if let Some(old) = self.key.take().filter(|old| old.path != key.path) {
                let folded = std::mem::take(&mut self.folded);
                self.elsewhere.insert(old.path, folded);
                self.folded = self.elsewhere.remove(&key.path).unwrap_or_default();
            }
            self.key = Some(key);
            self.probe = Some(probe);
            self.lines.clear();
            self.galley = None;
        }
        if let Some(galley) = &self.galley {
            if galley.job.text == text && !self.refolded {
                return galley.clone();
            }
        }
        if self.galley.as_ref().is_none_or(|old| old.job.text != text) {
            self.update(fonts, text, style);
        }
        self.refolded = false;
        let scale = self
            .probe
            .as_ref()
            .map_or(1.0, |probe| probe.pixels_per_point);
        let galley = Arc::new(self.join(text, scale));
        self.galley = Some(galley.clone());
        galley
    }

    /// Lay out the lines that differ and keep the rest.
    fn update(&mut self, fonts: &mut FontsView<'_>, text: &str, style: &Style) {
        let new: Vec<&str> = text.split('\n').collect();
        let old = std::mem::take(&mut self.lines);
        let same = |(old, new): &(&Line, &&str)| old.galley.job.text == ***new;
        let head = old.iter().zip(&new).take_while(same).count();
        let room = old.len().min(new.len()) - head;
        let backwards = old.iter().rev().zip(new.iter().rev());
        let tail = backwards.take(room).take_while(same).count();
        let (old_len, first_kept) = (old.len(), old.len() - tail);

        let language = Language::of(style.path);
        let plain = text.len() > MAX_HIGHLIGHT_BYTES;
        let mut old: Vec<Option<Line>> = old.into_iter().map(Some).collect();
        let mut inside = false;
        self.lines.reserve(new.len());
        for (index, line) in new.iter().enumerate() {
            let source = if index < head {
                Some(index)
            } else {
                (index + tail)
                    .checked_sub(new.len())
                    .map(|nth| first_kept + nth)
            };
            let kept = source
                .and_then(|at| old[at].take())
                .filter(|line| line.inside.0 == inside);
            let line = kept.unwrap_or_else(|| {
                let began = inside;
                let mut job = match language {
                    Language::Cpp if !plain => {
                        highlight_cpp(line, style.font, style.colors, &mut inside)
                    }
                    Language::Ini if !plain => highlight_ini(line, style.font, style.colors),
                    _ => LayoutJob::default(),
                };
                if job.sections.is_empty() {
                    // An empty line still needs the height of one.
                    job.text = (*line).to_owned();
                    job.sections.push(LayoutSection {
                        leading_space: 0.0,
                        wrap_indent: 0.0,
                        byte_range: 0.into()..line.len().into(),
                        format: TextFormat::simple(style.font.clone(), style.colors.text),
                    });
                }
                job.wrap.max_width = f32::INFINITY;
                Line {
                    galley: fonts.layout_job(job),
                    inside: (began, inside),
                }
            });
            inside = line.inside.1;
            self.lines.push(line);
        }

        if old_len > 0 {
            // Folds move with their lines. One whose first line went is gone.
            let replaced = old_len == new.len();
            self.folded = std::mem::take(&mut self.folded)
                .into_iter()
                .filter_map(|line| match line {
                    line if line < head || replaced => Some(line),
                    line if line >= first_kept => Some(line + new.len() - old_len),
                    _ => None,
                })
                .collect();
        }
        self.blocks = match language {
            Language::Cpp if !plain => crate::lines::blocks(text),
            _ => BTreeMap::new(),
        };
        self.folded.retain(|line| self.blocks.contains_key(line));
    }

    fn join(&self, text: &str, pixels_per_point: f32) -> Galley {
        let mut galleys: Vec<Arc<Galley>> =
            self.lines.iter().map(|line| line.galley.clone()).collect();
        for &first in &self.folded {
            let last = self.blocks.get(&first).copied().unwrap_or(first);
            for galley in galleys.iter_mut().take(last).skip(first + 1) {
                *galley = Arc::new(flat(galley));
            }
        }
        let mut job = LayoutJob {
            text: text.to_owned(),
            ..Default::default()
        };
        // The colours are in the lines. Without any section nothing is painted.
        job.sections.push(LayoutSection {
            leading_space: 0.0,
            wrap_indent: 0.0,
            byte_range: 0.into()..text.len().into(),
            format: TextFormat::default(),
        });
        job.wrap.max_width = f32::INFINITY;
        Galley::concat(Arc::new(job), &galleys, pixels_per_point)
    }

    /// The fold that hides this line: its first and last lines, which show.
    pub fn hidden_in(&self, line: usize) -> Option<(usize, usize)> {
        self.folded
            .iter()
            .filter_map(|first| Some((*first, *self.blocks.get(first)?)))
            .find(|(first, last)| *first < line && line < *last)
    }

    pub fn can_fold(&self, line: usize) -> bool {
        self.blocks.get(&line).is_some_and(|last| *last > line + 1)
    }

    pub fn is_folded(&self, line: usize) -> bool {
        self.folded.contains(&line)
    }

    /// Fold or unfold the block that starts on this line.
    pub fn toggle(&mut self, line: usize) {
        if !self.folded.remove(&line) && self.can_fold(line) {
            self.folded.insert(line);
        }
        self.refolded = true;
    }

    /// Make a line visible. True when something had to be unfolded.
    pub fn reveal(&mut self, line: usize) -> bool {
        let mut changed = false;
        while let Some((first, _)) = self.hidden_in(line) {
            self.folded.remove(&first);
            changed = true;
        }
        self.refolded |= changed;
        changed
    }

    /// The innermost block around a line that can still be folded.
    pub fn block_around(&self, line: usize) -> Option<usize> {
        self.blocks
            .iter()
            .rev()
            .find(|(first, last)| {
                **first <= line
                    && line <= **last
                    && self.can_fold(**first)
                    && !self.is_folded(**first)
            })
            .map(|(first, _)| *first)
    }

    pub fn fold_all(&mut self) {
        let all: Vec<usize> = self.blocks.keys().copied().collect();
        self.folded = all
            .into_iter()
            .filter(|line| self.can_fold(*line))
            .collect();
        self.refolded = true;
    }

    pub fn unfold_all(&mut self) {
        self.folded.clear();
        self.refolded = true;
    }

    /// The width of the longest line.
    pub fn width(&self) -> f32 {
        self.galley
            .as_ref()
            .map_or(0.0, |galley| galley.rect.width())
    }
}

/// A line that keeps its characters and takes no room.
fn flat(galley: &Galley) -> Galley {
    let mut galley = galley.clone();
    for placed in &mut galley.rows {
        let mut row: Row = (*placed.row).clone();
        row.size = Vec2::ZERO;
        row.visuals = RowVisuals::default();
        placed.row = Arc::new(row);
    }
    galley.rect = egui::Rect::ZERO;
    galley.num_vertices = 0;
    galley.num_indices = 0;
    galley
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::syntax_colors;

    /// Lays a text out with the lines kept so far, and from scratch.
    fn both(
        view: &mut CodeView,
        context: &egui::Context,
        text: &str,
    ) -> (Arc<Galley>, Arc<Galley>) {
        let style = Style {
            path: Path::new("a.ino"),
            font: &FontId::monospace(14.0),
            theme: Theme::Dark,
            colors: syntax_colors(Theme::Dark),
        };
        let mut found = None;
        let mut output = context.run_ui(egui::RawInput::default(), |ui| {
            ui.fonts_mut(|fonts| {
                let kept = view.layout(fonts, text, &style);
                let fresh = CodeView::default().layout(fonts, text, &style);
                found = Some((kept, fresh));
            });
        });
        output.textures_delta.clear();
        found.unwrap()
    }

    #[test]
    fn edits_give_the_same_picture_as_a_fresh_layout() {
        let (mut view, context) = (CodeView::default(), egui::Context::default());
        for text in [
            "void f() {\n  int a; // é\n}\n",
            "void f() {\n  int ab; // é\n}\n",
            "/* void f() {\n  int ab; // é\n}\n",
            "/* void f() {\n  int ab; */ int x;\n}\n",
            "",
            "one",
            "\n\none\n",
        ] {
            let (kept, fresh) = both(&mut view, &context, text);
            assert_eq!(kept.job.text, text);
            assert!(
                !kept.is_empty(),
                "egui paints nothing for a layout without sections"
            );
            assert_eq!(kept.rows, fresh.rows, "{text}");
            let characters: usize = kept
                .rows
                .iter()
                .map(|row| row.char_count_including_newline().0)
                .sum();
            assert_eq!(characters, text.chars().count());
        }
    }

    #[test]
    fn folds_hide_lines_and_follow_edits() {
        let (mut view, context) = (CodeView::default(), egui::Context::default());
        let text = "int a;\nvoid f() {\n  g();\n  h();\n}\n";
        let height = both(&mut view, &context, text).0.rect.height();
        assert!(view.can_fold(1) && !view.can_fold(0));
        view.toggle(1);
        let folded = both(&mut view, &context, text).0;
        assert!(folded.rect.height() < height * 0.7);
        assert_eq!(folded.rows.len(), 6);
        assert_eq!(view.hidden_in(3), Some((1, 4)));
        both(&mut view, &context, &format!("// new\n{text}"));
        assert!(view.is_folded(2) && !view.is_folded(1));
        assert!(view.reveal(4));
        assert_eq!(view.hidden_in(4), None);
        view.toggle(2);
        both(&mut view, &context, "int a;\n");
        assert_eq!(view.hidden_in(3), None);
    }
}
