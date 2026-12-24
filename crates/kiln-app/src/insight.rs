//! What Kiln knows about the project beyond its text: symbols, pins, memory,
//! crashes and the state of the setup. All of it is worked out away from the
//! interface and only drawn here.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, FontId, Frame, Label, Margin, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Ui,
};
use kiln_build::DiagnosticSeverity;
use kiln_insight::{
    crash::Crash,
    explain::{explain, Explanation},
    memory::{Area, MemoryMap},
    pins::{Board, Level, PinReport},
    source::{definitions, replace, search, symbols, word_at, Match, Symbol, SymbolKind},
    SourceFile,
};
use kiln_mcp::{Check, Health, ToolRegistry};

use crate::{
    app::{Activity, AppMessage, KilnApp},
    components::{
        app_palette, empty_state, field, icon_button, led, list_row, segmented, segmented_accent,
        text_at, text_button, virtual_rows, ButtonKind,
    },
    dialogs::dialog,
    icons::{self, Icon},
    panels::hint,
    theme::{
        palette, semibold, Palette, RADIUS_SM, RADIUS_XS, SPACE_MD, SPACE_SM, SPACE_XS, TEXT_BODY,
        TEXT_META, TEXT_SMALL,
    },
    views::{caption, note},
};

/// Wait for a pause in typing before reading the project again.
const SETTLE: Duration = Duration::from_millis(300);
const MAX_MATCHES: usize = 2_000;

pub(crate) struct Insight {
    /// Counts projects, so an answer about an earlier one is dropped.
    epoch: u64,
    changed: Option<Instant>,
    analysing: bool,
    sources: Arc<Vec<SourceFile>>,
    pub symbols: Vec<Symbol>,
    board: Option<&'static Board>,
    pub(crate) pins: PinReport,
    pin: Option<u8>,
    pub query: String,
    match_case: bool,
    focus: bool,
    searches: u64,
    searching: bool,
    matches: Vec<Match>,
    replacing: bool,
    replacement: String,
    /// Matches the user left out, by position in `matches`.
    skipped: HashSet<usize>,
    /// What the last replacement changed: path, text before, text after.
    replaced: Vec<(PathBuf, String, String)>,
    outline_filter: String,
    whole_project: bool,
    collapsed_symbols: HashSet<(String, usize)>,
    memory: Option<Result<MemoryMap, String>>,
    reading_memory: bool,
    ram: bool,
    crash_seen: Option<Instant>,
    pub crash: Option<Crash>,
    pub show_checks: bool,
    checks: Option<Result<Vec<Check>, String>>,
    explained: HashMap<String, Option<Explanation>>,
}

impl Insight {
    pub(crate) fn sources(&self) -> &[SourceFile] {
        &self.sources
    }

    /// Pins the sketch names: number, label, and whether `analogRead` uses it.
    pub(crate) fn pin_summary(&self) -> String {
        if self.board.is_none() {
            return "No board map".into();
        }
        format!(
            "{} in use · {} notices",
            self.pins.pins.len(),
            self.pins.issues.len()
        )
    }
    pub(crate) fn used_pins(&self) -> Vec<(u8, String, bool)> {
        let label = |used: &kiln_insight::pins::PinUse| match &used.name {
            Some(name) => format!("{}  {name}", used.label),
            None => used.label.clone(),
        };
        let analog = |used: &kiln_insight::pins::PinUse| {
            used.modes.iter().any(|mode| mode == "analog input")
        };
        self.pins
            .pins
            .iter()
            .map(|used| (used.number, label(used), analog(used)))
            .collect()
    }
}

impl Default for Insight {
    fn default() -> Self {
        Self {
            epoch: 0,
            changed: Some(Instant::now()),
            analysing: false,
            sources: Default::default(),
            symbols: Vec::new(),
            board: None,
            pins: PinReport::default(),
            pin: None,
            query: String::new(),
            match_case: false,
            focus: false,
            searches: 0,
            searching: false,
            matches: Vec::new(),
            replacing: false,
            replacement: String::new(),
            skipped: HashSet::new(),
            replaced: Vec::new(),
            outline_filter: String::new(),
            whole_project: false,
            collapsed_symbols: HashSet::new(),
            memory: None,
            reading_memory: false,
            ram: false,
            crash_seen: None,
            crash: None,
            show_checks: false,
            checks: None,
            explained: HashMap::new(),
        }
    }
}

impl Insight {
    /// Everything forgotten, for a newly opened project.
    pub fn restarted(&self) -> Self {
        Self {
            epoch: self.epoch + 1,
            ..Default::default()
        }
    }

    /// The text, the files or the board changed.
    pub fn touch(&mut self) {
        self.changed = Some(Instant::now());
    }

    pub fn forget_memory(&mut self) {
        self.memory = None;
    }

    /// A serial line that starts a crash report; the rest follows shortly.
    pub fn crash_began(&mut self) {
        self.crash_seen = Some(Instant::now());
    }

    pub fn explanation(&mut self, message: &str) -> Option<Explanation> {
        if let Some(known) = self.explained.get(message) {
            return known.clone();
        }
        let found = explain(message);
        self.explained.insert(message.to_owned(), found.clone());
        found
    }

    fn busy(&self) -> bool {
        self.analysing
            || self.searching
            || self.reading_memory
            || self.crash_seen.is_some()
            || (self.show_checks && self.checks.is_none())
    }
}

/// Answers from the background, each for the project it was asked about.
pub(crate) enum Found {
    Analysis(Box<Analysis>),
    Matches(u64, Vec<Match>),
    Memory(Result<MemoryMap, String>),
    Crash(Option<Crash>),
    Checks(Result<Vec<Check>, String>),
}

#[derive(Default)]
pub(crate) struct Analysis {
    sources: Vec<SourceFile>,
    symbols: Vec<Symbol>,
    board: Option<&'static Board>,
    pins: PinReport,
}

fn analyse(registry: &ToolRegistry) -> Analysis {
    let sources = registry.sources().unwrap_or_default();
    let board = registry.board().ok().flatten();
    Analysis {
        symbols: sources
            .iter()
            .filter(|file| SourceFile::is_code(&file.path))
            .flat_map(symbols)
            .collect(),
        pins: kiln_insight::pins::pin_report(&sources, board),
        board,
        sources,
    }
}

/// A remark about one line of the open file.
#[derive(Clone)]
pub(crate) struct Mark {
    pub line: usize,
    pub column: Option<usize>,
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub detail: String,
}

/// A line of the Problems list: from the last build, or about a pin.
#[derive(Clone)]
pub(crate) struct Problem {
    pub severity: DiagnosticSeverity,
    pub message: String,
    pub path: Option<PathBuf>,
    pub line: usize,
    pub column: usize,
    pub explanation: Option<Explanation>,
}

fn severity(level: Level) -> Option<DiagnosticSeverity> {
    match level {
        Level::Error => Some(DiagnosticSeverity::Error),
        Level::Warning => Some(DiagnosticSeverity::Warning),
        Level::Note => None,
    }
}

pub(crate) fn severity_tone(severity: DiagnosticSeverity, colors: &Palette) -> Color32 {
    match severity {
        DiagnosticSeverity::Error => colors.error,
        DiagnosticSeverity::Warning => colors.warning,
        DiagnosticSeverity::Note => colors.muted,
    }
}

/// The path a source file has in the explorer and the editor.
fn native(path: &str) -> PathBuf {
    path.split('/').collect()
}

impl KilnApp {
    /// Start whatever background reading has become necessary.
    pub(crate) fn tick_insight(&mut self, context: &egui::Context) {
        let Some(registry) = self.registry.clone() else {
            return;
        };
        let epoch = self.insight.epoch;
        let sender = self.message_tx.clone();
        if let Some(changed) = self.insight.changed {
            if !self.insight.analysing && changed.elapsed() >= SETTLE {
                self.insight.changed = None;
                self.insight.analysing = true;
                self.sync_target();
                let (registry, sender) = (registry.clone(), sender.clone());
                self.handle.spawn_blocking(move || {
                    let found = Found::Analysis(Box::new(analyse(&registry)));
                    let _ = sender.send(AppMessage::Insight(epoch, found));
                });
            }
            context.request_repaint_after(SETTLE);
        }
        // The backtrace arrives within a few lines of the first one.
        let settled = |since: &Instant| since.elapsed() >= Duration::from_millis(600);
        if self.insight.crash_seen.as_ref().is_some_and(settled) {
            self.insight.crash_seen = None;
            let text = self.serial.text();
            self.handle.spawn_blocking(move || {
                let crash = registry.crash(&text).ok().flatten();
                let _ = sender.send(AppMessage::Insight(epoch, Found::Crash(crash)));
            });
        }
        if self.insight.busy() {
            context.request_repaint_after(Duration::from_millis(50));
        }
    }

    pub(crate) fn accept_insight(&mut self, epoch: u64, found: Found) {
        if epoch != self.insight.epoch {
            return;
        }
        match found {
            Found::Analysis(analysis) => {
                let insight = &mut self.insight;
                insight.analysing = false;
                insight.sources = Arc::new(analysis.sources);
                insight.symbols = analysis.symbols;
                insight.board = analysis.board;
                insight.pins = analysis.pins;
                if !insight.query.is_empty() {
                    self.search_project();
                }
            }
            Found::Matches(id, matches) if id == self.insight.searches => {
                self.insight.searching = false;
                if self.insight.matches != matches {
                    self.insight.skipped.clear();
                }
                self.insight.matches = matches;
            }
            Found::Matches(..) => {}
            Found::Memory(memory) => {
                self.insight.reading_memory = false;
                self.insight.memory = Some(memory);
            }
            Found::Crash(crash) => {
                if crash.is_some() {
                    self.status = "The board crashed".into();
                    self.insight.crash = crash;
                }
            }
            Found::Checks(checks) => self.insight.checks = Some(checks),
        }
    }

    /// Answer at once, for renders and tests that do not wait.
    #[cfg(test)]
    pub(crate) fn analyse_now(&mut self) {
        self.sync_target();
        let registry = self.registry.clone().unwrap();
        self.insight.changed = None;
        let analysis = Found::Analysis(Box::new(analyse(&registry)));
        self.accept_insight(self.insight.epoch, analysis);
        let insight = &self.insight;
        let matches = search(
            &insight.sources,
            &insight.query,
            insight.match_case,
            MAX_MATCHES,
        );
        self.accept_insight(insight.epoch, Found::Matches(insight.searches, matches));
    }

    #[cfg(test)]
    pub(crate) fn plan_replacement(&mut self, query: &str, with: &str) {
        self.insight.query = query.into();
        self.insight.replacing = true;
        self.insight.replacement = with.into();
        self.analyse_now();
    }

    #[cfg(test)]
    pub(crate) fn show_found(&mut self, found: Found) {
        self.accept_insight(self.insight.epoch, found);
    }

    /// Open a file with the caret at a place in it.
    pub(crate) fn go_to(&mut self, path: PathBuf, line: usize, column: usize) {
        match self.select_file(path) {
            Ok(()) => self.pending_jump = Some((line, column.max(1))),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// Symbols the palette and the outline can jump to.
    pub(crate) fn go_to_symbol(&mut self, path: &str, line: usize) {
        self.go_to(native(path), line, 1);
    }

    /// Jump from the name at the caret to where it is defined.
    pub(crate) fn go_to_definition(&mut self) {
        if self.word_at_caret().is_some() && self.ask_definition() {
            return;
        }
        self.find_definition_by_name();
    }

    /// Without a language server, the name alone has to do.
    pub(crate) fn find_definition_by_name(&mut self) {
        let Some(name) = self.word_at_caret() else {
            self.status = "Place the caret on a name first".into();
            return;
        };
        let found = definitions(&self.insight.sources, &name);
        let here = |symbol: &&Symbol| {
            symbol.line == self.cursor_line
                && self.active_file.as_deref() == Some(native(&symbol.path).as_path())
        };
        // From a definition, go on to the next one, such as the declaration.
        let target = found.iter().find(|symbol| !here(symbol)).cloned();
        match target {
            Some(symbol) => {
                self.status = format!("{} in {}", symbol.name, symbol.path);
                self.go_to_symbol(&symbol.path, symbol.line);
            }
            None if found.is_empty() => {
                self.status = format!("{name} is not defined in this project");
            }
            None => self.status = format!("{name} is defined here"),
        }
    }

    /// List every place that mentions the name at the caret.
    pub(crate) fn find_references(&mut self) {
        match self.word_at_caret() {
            Some(name) => {
                self.insight.query = name;
                self.insight.match_case = true;
                self.show_activity(Activity::Search);
                self.search_project();
            }
            None => self.status = "Place the caret on a name first".into(),
        }
    }

    fn word_at_caret(&self) -> Option<String> {
        let at = crate::editor::char_index(&self.editor_text, self.cursor_line, self.cursor_column);
        word_at(&self.editor_text, at?)
    }

    /// Show the search panel, looking for the marked text if there is any.
    pub(crate) fn open_search(&mut self) {
        if let Some(marked) = self.find.marked() {
            self.insight.query = marked.to_owned();
            self.search_project();
        }
        self.insight.focus = true;
        self.show_activity(Activity::Search);
    }

    pub(crate) fn open_outline(&mut self) {
        self.insight.focus = true;
        self.show_activity(Activity::Outline);
    }

    fn search_project(&mut self) {
        self.insight.searches += 1;
        if self.insight.query.trim().is_empty() {
            self.insight.matches.clear();
            self.insight.skipped.clear();
            self.insight.searching = false;
            return;
        }
        self.insight.searching = true;
        let (id, epoch) = (self.insight.searches, self.insight.epoch);
        let sources = self.insight.sources.clone();
        let (query, match_case) = (self.insight.query.clone(), self.insight.match_case);
        let sender = self.message_tx.clone();
        self.handle.spawn_blocking(move || {
            let matches = search(&sources, &query, match_case, MAX_MATCHES);
            let _ = sender.send(AppMessage::Insight(epoch, Found::Matches(id, matches)));
        });
    }

    /// Change the chosen matches in every file. Open files change in the editor
    /// and are saved unless they already held unsaved edits.
    pub(crate) fn replace_in_project(&mut self) {
        let insight = &self.insight;
        let mut places: Vec<(PathBuf, Vec<(usize, usize)>)> = Vec::new();
        for (index, found) in insight.matches.iter().enumerate() {
            if insight.skipped.contains(&index) {
                continue;
            }
            let path = native(&found.path);
            if places.last().is_none_or(|(last, _)| *last != path) {
                places.push((path.clone(), Vec::new()));
            }
            if let Some((_, list)) = places.last_mut() {
                list.push((found.line, found.column));
            }
        }
        let (query, with, case) = (
            insight.query.clone(),
            insight.replacement.clone(),
            insight.match_case,
        );
        // Work everything out first, so a surprise changes nothing at all.
        let mut changes = Vec::new();
        for (path, list) in &places {
            let before = match self.text_of(path) {
                Ok(text) => text,
                Err(error) => {
                    self.error = Some(error);
                    return;
                }
            };
            match replace(&before, &query, &with, case, list) {
                Some(after) => changes.push((path.clone(), before, after)),
                None => {
                    self.error = Some(format!(
                        "{} changed since the search. Nothing was replaced.",
                        crate::views::slashed(path)
                    ));
                    self.insight.touch();
                    return;
                }
            }
        }
        let count: usize = places.iter().map(|(_, list)| list.len()).sum();
        self.insight.replaced.clear();
        for (path, before, after) in changes {
            if let Err(error) = self.put_text(&path, &after) {
                self.error = Some(format!("{}: {error}", crate::views::slashed(&path)));
                break;
            }
            self.insight.replaced.push((path, before, after));
        }
        self.status = format!(
            "Replaced {count} {} in {} {}",
            if count == 1 { "match" } else { "matches" },
            self.insight.replaced.len(),
            if self.insight.replaced.len() == 1 {
                "file"
            } else {
                "files"
            },
        );
        self.insight.matches.clear();
        self.insight.skipped.clear();
        self.sync_active_editor();
        self.insight.touch();
    }

    /// Take the last replacement back in every file that still holds it.
    fn undo_replace(&mut self) {
        let mut kept = Vec::new();
        for (path, before, after) in std::mem::take(&mut self.insight.replaced) {
            let same = self.text_of(&path).is_ok_and(|text| text == after);
            if !same || self.put_text(&path, &before).is_err() {
                kept.push(crate::views::slashed(&path));
            }
        }
        if kept.is_empty() {
            self.status = "Took the replacement back".into();
        } else {
            self.error = Some(format!(
                "These files changed since and were left alone: {}",
                kept.join(", ")
            ));
        }
        self.sync_active_editor();
        self.insight.touch();
    }

    fn text_of(&self, path: &Path) -> Result<String, String> {
        let open = self.editors.lock().ok().and_then(|e| e.text(path));
        match (open, &self.project) {
            (Some(text), _) => Ok(text),
            (None, Some(project)) => project.read_file(path).map_err(|error| error.to_string()),
            (None, None) => Err("No project is open.".into()),
        }
    }

    fn put_text(&self, path: &Path, text: &str) -> Result<(), String> {
        let mut editors = self
            .editors
            .lock()
            .map_err(|_| "The editor is unavailable.".to_owned())?;
        if !editors.contains(path) {
            let project = self.project.as_ref().ok_or("No project is open.")?;
            return project
                .write_file(path, text)
                .map(|_| ())
                .map_err(|error| error.to_string());
        }
        let unsaved = editors.is_dirty(path);
        editors
            .apply_text(path, text.to_owned(), kiln_project::EditOrigin::User)
            .map_err(|error| error.to_string())?;
        if unsaved {
            return Ok(());
        }
        editors.save(path).map_err(|error| error.to_string())
    }

    pub(crate) fn show_search_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let mut changed = false;
        let (mut replace_now, mut undo) = (false, false);
        Frame::new()
            .inner_margin(Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8))
            .show(ui, |ui| {
                let hint = "Search every file";
                let input = field(ui, &mut self.insight.query, hint, f32::INFINITY);
                if std::mem::take(&mut self.insight.focus) {
                    input.request_focus();
                }
                changed |= input.changed();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    changed |= ui
                        .checkbox(&mut self.insight.match_case, "Match case")
                        .changed();
                    ui.checkbox(&mut self.insight.replacing, "Replace");
                });
                if self.insight.replacing {
                    ui.add_space(6.0);
                    let hint = "Replace with";
                    field(ui, &mut self.insight.replacement, hint, f32::INFINITY);
                    ui.add_space(6.0);
                    let count = self.insight.matches.len() - self.insight.skipped.len();
                    ui.horizontal(|ui| {
                        let ready = count > 0
                            && !self.insight.searching
                            && !self.insight.analysing
                            && self.insight.changed.is_none()
                            && !self.agent_writing;
                        let label = match count {
                            0 => "Replace".to_owned(),
                            _ => format!("Replace {count}"),
                        };
                        replace_now = text_button(ui, &label, ButtonKind::Primary, ready).clicked();
                        if !self.insight.replaced.is_empty() {
                            undo = text_button(ui, "Undo", ButtonKind::Quiet, !self.agent_writing)
                                .on_hover_text("Take the last replacement back in every file")
                                .clicked();
                        }
                    });
                }
            });
        if replace_now {
            self.replace_in_project();
        }
        if undo {
            self.undo_replace();
        }
        ui.add_space(6.0);
        if changed {
            self.search_project();
        }
        if self.insight.query.trim().is_empty() {
            note(ui, "Type a word, or put the caret on a name and press Shift+F12 to see where it is used.");
            return;
        }
        if self.insight.matches.is_empty() {
            note(
                ui,
                if self.insight.searching {
                    "Searching…"
                } else {
                    "Nothing in this project matches."
                },
            );
            return;
        }

        enum Row<'a> {
            File(&'a str, usize),
            Line(usize, &'a Match),
        }
        let matches = &self.insight.matches;
        let mut rows = Vec::new();
        let mut index = 0;
        for group in matches.chunk_by(|a, b| a.path == b.path) {
            rows.push(Row::File(&group[0].path, group.len()));
            for found in group {
                rows.push(Row::Line(index, found));
                index += 1;
            }
        }
        let replacing = self.insight.replacing;
        let replacement = self.insight.replacement.clone();
        let mut toggled = None;
        let files = rows.len() - matches.len();
        let count = matches.len();
        note(
            ui,
            &match (count, files) {
                (1, _) => "1 match".to_owned(),
                (MAX_MATCHES, _) => format!("The first {MAX_MATCHES} matches"),
                (_, 1) => format!("{count} matches"),
                _ => format!("{count} matches in {files} files"),
            },
        );
        let folded = |text: &str| {
            if self.insight.match_case {
                text.to_owned()
            } else {
                text.to_ascii_lowercase()
            }
        };
        let needle = folded(&self.insight.query);
        let mut jump = None;
        let list = ScrollArea::vertical()
            .id_salt("search-results")
            .auto_shrink([false, false]);
        virtual_rows(ui, list, 24.0, rows.len(), |ui, range| {
            Frame::new()
                .inner_margin(Margin::symmetric(6, 0))
                .show(ui, |ui| {
                    for row in &rows[range] {
                        match row {
                            Row::File(path, count) => {
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 24.0),
                                    Sense::hover(),
                                );
                                let font = FontId::proportional(TEXT_SMALL);
                                let right = text_at(
                                    ui.painter(),
                                    rect.right_center() - vec2(8.0, 0.0),
                                    Align2::RIGHT_CENTER,
                                    &count.to_string(),
                                    font,
                                    colors.muted,
                                    40.0,
                                );
                                text_at(
                                    ui.painter(),
                                    rect.left_center() + vec2(4.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    path,
                                    semibold(TEXT_SMALL),
                                    colors.text_secondary,
                                    right.left() - rect.left() - 12.0,
                                );
                            }
                            Row::Line(index, found) => {
                                let indent = if replacing { 22.0 } else { 0.0 };
                                let included = !self.insight.skipped.contains(index);
                                let text = found.text.trim();
                                let name = format!("{}:{} {text}", found.path, found.line);
                                let (rect, response) = list_row(ui, 24.0, false, &name);
                                let font = FontId::monospace(TEXT_SMALL);
                                let line = text_at(
                                    ui.painter(),
                                    rect.left_center() + vec2(34.0 + indent, 0.0),
                                    Align2::RIGHT_CENTER,
                                    &found.line.to_string(),
                                    FontId::monospace(TEXT_META),
                                    colors.muted,
                                    34.0,
                                );
                                // Start near the match when it is far along the line.
                                let at = folded(text).find(&needle).unwrap_or(0);
                                let from = text[..at]
                                    .char_indices()
                                    .rev()
                                    .nth(11)
                                    .map_or(0, |(index, _)| index);
                                let from = if at > 24 { from } else { 0 };
                                let left = line.right() + 8.0;
                                let width = ui.fonts_mut(|fonts| fonts.glyph_width(&font, '0'));
                                let columns = |text: &str| text.chars().count() as f32 * width;
                                let start = left + columns(&text[from..at]);
                                let end = (start + columns(&self.insight.query)).min(rect.right());
                                ui.painter().rect_filled(
                                    Rect::from_x_y_ranges(start..=end, rect.y_range().shrink(4.0)),
                                    CornerRadius::same(2),
                                    if replacing && included {
                                        colors.error.gamma_multiply(0.3)
                                    } else {
                                        colors.warning.gamma_multiply(0.28)
                                    },
                                );
                                // Show the line as it will be, old text first.
                                let shown = &text[from..];
                                let cut = at - from + self.insight.query.len();
                                let preview = match shown.get(..cut) {
                                    Some(head) if replacing && included => {
                                        let added = (end + columns(&replacement)).min(rect.right());
                                        ui.painter().rect_filled(
                                            Rect::from_x_y_ranges(
                                                end..=added,
                                                rect.y_range().shrink(4.0),
                                            ),
                                            CornerRadius::same(2),
                                            colors.success.gamma_multiply(0.3),
                                        );
                                        format!("{head}{replacement}{}", &shown[cut..])
                                    }
                                    _ => shown.to_owned(),
                                };
                                text_at(
                                    ui.painter(),
                                    pos2(left, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    &preview,
                                    font,
                                    colors.text,
                                    rect.right() - left - 4.0,
                                );
                                if replacing {
                                    let spot = Rect::from_center_size(
                                        rect.left_center() + vec2(12.0, 0.0),
                                        vec2(18.0, 18.0),
                                    );
                                    let mut on = included;
                                    // A child of its own, so it does not push the rows.
                                    let mut place = ui.new_child(
                                        egui::UiBuilder::new()
                                            .id_salt(("replace", index))
                                            .max_rect(spot),
                                    );
                                    let tick =
                                        place.put(spot, egui::Checkbox::without_text(&mut on));
                                    tick.widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::Role::CheckBox,
                                            true,
                                            on,
                                            format!("Replace in {name}"),
                                        )
                                    });
                                    if tick.clicked() {
                                        toggled = Some(*index);
                                        continue;
                                    }
                                }
                                if response.on_hover_text(text).clicked() {
                                    jump = Some((native(&found.path), found.line, found.column));
                                }
                            }
                        }
                    }
                });
        });
        if let Some(index) = toggled {
            if !self.insight.skipped.remove(&index) {
                self.insight.skipped.insert(index);
            }
        }
        if let Some((path, line, column)) = jump {
            self.go_to(path, line, column);
        }
    }

    pub(crate) fn show_outline_panel(&mut self, ui: &mut Ui, embedded: bool) {
        let colors = palette(self.settings.theme);
        let current = self.active_file.as_deref().map(crate::views::slashed);
        if !embedded {
            Frame::new()
                .inner_margin(Margin::symmetric(SPACE_SM as i8, SPACE_XS as i8))
                .show(ui, |ui| {
                    let input = field(
                        ui,
                        &mut self.insight.outline_filter,
                        "Filter names",
                        f32::INFINITY,
                    );
                    if std::mem::take(&mut self.insight.focus) {
                        input.request_focus();
                    }
                    ui.add_space(SPACE_SM);
                    let scopes = [(false, "This file"), (true, "Project")];
                    segmented(ui, &scopes, &mut self.insight.whole_project);
                });
            ui.add_space(SPACE_XS);
        }
        let whole = !embedded && self.insight.whole_project;
        if !whole && current.is_none() {
            note(ui, "Open a source file to see its structure.");
            return;
        }
        let filter = self.insight.outline_filter.trim().to_lowercase();
        let filter = if embedded { "" } else { filter.as_str() };
        let mut files = BTreeMap::<&str, Vec<&Symbol>>::new();
        for symbol in &self.insight.symbols {
            if whole || Some(&symbol.path) == current.as_ref() {
                files.entry(&symbol.path).or_default().push(symbol);
            }
        }
        enum Row<'a> {
            File(&'a str),
            Symbol(&'a Symbol, usize, bool),
        }
        let mut rows = Vec::new();
        let collapsed = &mut self.insight.collapsed_symbols;
        for (file, symbols) in files {
            let parents: HashMap<_, _> = symbols.iter().map(|s| (s.line, s.parent_line)).collect();
            let children: HashSet<_> = symbols.iter().filter_map(|s| s.parent_line).collect();
            let mut matches = HashSet::new();
            if !filter.is_empty() {
                for symbol in &symbols {
                    if !symbol.name.to_lowercase().contains(filter) {
                        continue;
                    }
                    let mut parent = Some(symbol.line);
                    while let Some(line) = parent.filter(|line| matches.insert(*line)) {
                        parent = parents.get(&line).copied().flatten();
                    }
                }
                if matches.is_empty() {
                    continue;
                }
            }
            if whole {
                rows.push(Row::File(file));
            }
            let mut levels = HashMap::new();
            for symbol in symbols {
                let parent = symbol
                    .parent_line
                    .and_then(|line| levels.get(&line).copied());
                let (level, hidden) = parent.unwrap_or((0, false));
                let key = (file.to_owned(), symbol.line);
                levels.insert(
                    symbol.line,
                    (
                        level + 1,
                        hidden || (filter.is_empty() && collapsed.contains(&key)),
                    ),
                );
                if !hidden && (filter.is_empty() || matches.contains(&symbol.line)) {
                    rows.push(Row::Symbol(symbol, level, children.contains(&symbol.line)));
                }
            }
        }
        if rows.is_empty() {
            note(
                ui,
                if self.insight.changed.is_some() || self.insight.analysing {
                    "Reading source symbols…"
                } else if filter.is_empty() {
                    "No functions, types or variables here yet."
                } else {
                    "No name matches the filter."
                },
            );
            return;
        }
        // The symbol the caret is in: the last one that starts above it.
        let active = self
            .insight
            .symbols
            .iter()
            .filter(|symbol| Some(&symbol.path) == current.as_ref())
            .filter(|symbol| symbol.line <= self.cursor_line)
            .max_by_key(|symbol| symbol.line)
            .map(|symbol| (symbol.line, symbol.path.clone()));
        let mut jump = None;
        let mut toggle = None;
        let list = ScrollArea::vertical()
            .id_salt(("outline", embedded))
            .auto_shrink([false, false]);
        virtual_rows(ui, list, 26.0, rows.len(), |ui, range| {
            Frame::new()
                .inner_margin(Margin::symmetric(6, 0))
                .show(ui, |ui| {
                    for row in &rows[range] {
                        let Row::Symbol(symbol, depth, expandable) = row else {
                            if let Row::File(path) = row {
                                let (rect, _) = list_row(ui, 26.0, false, path);
                                text_at(
                                    ui.painter(),
                                    rect.left_center() + vec2(SPACE_SM, 0.0),
                                    Align2::LEFT_CENTER,
                                    path,
                                    semibold(TEXT_SMALL),
                                    colors.text_secondary,
                                    rect.width() - SPACE_MD,
                                );
                            }
                            continue;
                        };
                        let on = active.as_ref().is_some_and(|(line, path)| {
                            *line == symbol.line && *path == symbol.path
                        });
                        let (rect, response) = list_row(ui, 26.0, on, &symbol.name);
                        let y = rect.center().y;
                        let left = rect.left()
                            + SPACE_XS
                            + (*depth as f32 * 12.0).min(rect.width() * 0.24);
                        let key = (symbol.path.clone(), symbol.line);
                        let arrow =
                            Rect::from_center_size(pos2(left + 8.0, y), vec2(16.0, rect.height()));
                        if *expandable && filter.is_empty() {
                            let closed = collapsed.contains(&key);
                            let icon = if closed {
                                Icon::ChevronRight
                            } else {
                                Icon::ChevronDown
                            };
                            icons::paint_centered(
                                ui.painter(),
                                icon,
                                arrow.center(),
                                11.0,
                                colors.muted,
                            );
                            let action = if closed { "Expand" } else { "Collapse" };
                            let arrow =
                                ui.interact(arrow, response.id.with("expand"), Sense::click());
                            arrow.widget_info(|| {
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    true,
                                    format!("{action} {}", symbol.name),
                                )
                            });
                            if arrow.on_hover_text(format!("{action} members")).clicked() {
                                toggle = Some(key);
                            }
                        }
                        symbol_mark(ui, symbol.kind, pos2(left + 25.0, y));
                        let place = symbol.line.to_string();
                        let place = text_at(
                            ui.painter(),
                            pos2(rect.right() - 8.0, y),
                            Align2::RIGHT_CENTER,
                            &place,
                            FontId::monospace(TEXT_META),
                            colors.muted,
                            rect.width() * 0.45,
                        );
                        let left = left + 37.0;
                        text_at(
                            ui.painter(),
                            pos2(left, y),
                            Align2::LEFT_CENTER,
                            &symbol.name,
                            FontId::proportional(TEXT_BODY),
                            colors.text,
                            place.left() - left - 8.0,
                        );
                        let about = format!(
                            "{}\n{}:{} · Click to jump",
                            symbol.text, symbol.path, symbol.line
                        );
                        if response.on_hover_text(about).clicked() {
                            jump = Some((symbol.path.clone(), symbol.line, symbol.name.clone()));
                        }
                    }
                });
        });
        if let Some(key) = toggle {
            if !collapsed.remove(&key) {
                collapsed.insert(key);
            }
        } else if let Some((path, line, name)) = jump {
            match self.select_file(native(&path)) {
                Ok(()) => {
                    let needle = name.rsplit("::").next().unwrap_or(&name);
                    let column = self
                        .editor_text
                        .lines()
                        .nth(line - 1)
                        .and_then(|text| {
                            let word = |character: Option<char>| {
                                character.is_some_and(|character| {
                                    character.is_alphanumeric() || character == '_'
                                })
                            };
                            let (byte, _) = text.match_indices(needle).find(|(byte, _)| {
                                !word(text[..*byte].chars().next_back())
                                    && !word(text[byte + needle.len()..].chars().next())
                            })?;
                            Some(text[..byte].chars().count() + 1)
                        })
                        .unwrap_or(1);
                    self.pending_jump = Some((line, column));
                    self.status = format!("{name} · {path}:{line}");
                    ui.ctx().request_repaint();
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
    }

    /// Remarks for the open file, worst first on each line.
    pub(crate) fn marks(&mut self, path: &Path) -> Vec<Mark> {
        let mut marks: Vec<Mark> = self
            .problems()
            .into_iter()
            .filter(|problem| problem.path.as_deref() == Some(path))
            .map(|problem| Mark {
                line: problem.line,
                column: Some(problem.column).filter(|column| *column > 1),
                severity: problem.severity,
                detail: problem
                    .explanation
                    .map(|found| format!("{} {}", found.cause, found.fix))
                    .unwrap_or_default(),
                message: problem.message,
            })
            .collect();
        marks.sort_by_key(|mark| (mark.line, rank(mark.severity)));
        marks
    }

    /// Everything to look at: what the compiler said, then live pin conflicts.
    pub(crate) fn problems(&mut self) -> Vec<Problem> {
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        let mut problems: Vec<Problem> = Vec::new();
        for diagnostic in &self.diagnostics {
            let path = diagnostic.path.as_ref().map(|path| {
                let inside = root.as_ref().and_then(|root| path.strip_prefix(root).ok());
                inside.unwrap_or(path).to_path_buf()
            });
            problems.push(Problem {
                severity: diagnostic.severity,
                message: diagnostic.message.clone(),
                path,
                line: diagnostic.line.unwrap_or(1) as usize,
                column: diagnostic.column.unwrap_or(1) as usize,
                explanation: self.insight.explanation(&diagnostic.message),
            });
        }
        for issue in &self.insight.pins.issues {
            let Some(severity) = severity(issue.level) else {
                continue;
            };
            problems.push(Problem {
                severity,
                message: issue.message.clone(),
                path: Some(native(&issue.path)),
                line: issue.line,
                column: 1,
                explanation: None,
            });
        }
        for problem in self.language_problems() {
            // The compiler's own words win.
            let known = problems
                .iter()
                .any(|known| known.path == problem.path && known.line == problem.line);
            if !known {
                problems.push(problem);
            }
        }
        problems
    }

    pub(crate) fn needs_old_text(&self) -> bool {
        !self.diagnostics.is_empty() || self.debug.has_stops()
    }

    /// Keep problems and breakpoints on their lines while the text changes.
    pub(crate) fn follow_edit(&mut self, before: &str) {
        let Some(active) = self.active_file.clone() else {
            return;
        };
        let after = &self.editor_text;
        let (old, new) = (before.lines().count(), after.lines().count());
        if !self.needs_old_text() || old == new {
            return;
        }
        let same = before
            .lines()
            .rev()
            .zip(after.lines().rev())
            .take_while(|(a, b)| a == b)
            .count();
        let moved = |line: usize| {
            let line = if line > old - same {
                line + new - old
            } else {
                line.min(new)
            };
            line.max(1)
        };
        self.debug.move_stops(&active, moved);
        let root = self.project.as_ref().map(|p| p.root().to_path_buf());
        for diagnostic in &mut self.diagnostics {
            let here = diagnostic.path.as_ref().is_some_and(|path| {
                let inside = root.as_ref().and_then(|root| path.strip_prefix(root).ok());
                inside.unwrap_or(path) == active
            });
            if let Some(line) = diagnostic.line.as_mut().filter(|_| here) {
                *line = moved(*line as usize) as _;
            }
        }
    }

    pub(crate) fn show_pins_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let report = std::mem::take(&mut self.insight.pins);
        let mut jump = None;
        ScrollArea::vertical()
            .id_salt("pins")
            .auto_shrink([false, false])
            .content_margin(Margin::symmetric(SPACE_SM as i8, 0))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if text_button(ui, "Board reference…", ButtonKind::Secondary, true).clicked() {
                    self.open_board_reference();
                }
                ui.add_space(SPACE_SM);
                for issue in &report.issues {
                    let tone = severity(issue.level)
                        .map_or(colors.muted, |level| severity_tone(level, &colors));
                    let response = Frame::new()
                        .inner_margin(Margin::symmetric(4, 5))
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 7.0;
                                let (mark, _) =
                                    ui.allocate_exact_size(vec2(14.0, 16.0), Sense::hover());
                                icons::paint_centered(
                                    ui.painter(),
                                    Icon::Warning,
                                    mark.center(),
                                    13.0,
                                    tone,
                                );
                                ui.add(
                                    Label::new(
                                        RichText::new(&issue.message)
                                            .size(TEXT_SMALL)
                                            .color(colors.text),
                                    )
                                    .selectable(false)
                                    .wrap(),
                                );
                            });
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    crate::components::focus_ring(ui, response.rect, &response);
                    if response.clicked() {
                        jump = Some((issue.path.clone(), issue.line));
                    }
                }
                if !report.issues.is_empty() {
                    ui.add_space(SPACE_MD);
                }
                match self.insight.board {
                    Some(board) => {
                        hint(ui, &format!("Code map · {}", board.name));
                        ui.add_space(SPACE_SM);
                        if let Some(pin) = pinout(ui, &colors, board, &report, self.insight.pin) {
                            self.insight.pin = Some(pin);
                            jump = report
                                .pins
                                .iter()
                                .find(|used| used.number == pin)
                                .and_then(|used| used.sites.first())
                                .map(|site| (site.path.clone(), site.line));
                        }
                        ui.add_space(SPACE_MD);
                    }
                    None => {
                        hint(ui, "Kiln has no pin map for this board. Pins are listed but not checked.");
                        ui.add_space(SPACE_SM);
                    }
                }
                caption(ui, "Used in the code");
                if report.pins.is_empty() {
                    note(ui, "No pin is used yet. Pins from pinMode, digitalWrite and similar calls appear here.");
                }
                for used in &report.pins {
                    let name = used.name.as_deref().unwrap_or("");
                    let on = self.insight.pin == Some(used.number);
                    let (rect, response) =
                        list_row(ui, 26.0, on, &format!("Pin {} {name}", used.label));
                    let y = rect.center().y;
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + 8.0, y),
                        Align2::LEFT_CENTER,
                        &used.label,
                        FontId::monospace(TEXT_SMALL),
                        colors.accent,
                        56.0,
                    );
                    let modes = text_at(
                        ui.painter(),
                        pos2(rect.right() - 8.0, y),
                        Align2::RIGHT_CENTER,
                        &used.modes.join(", "),
                        FontId::proportional(TEXT_META),
                        colors.muted,
                        rect.width() * 0.45,
                    );
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + 62.0, y),
                        Align2::LEFT_CENTER,
                        name,
                        FontId::proportional(TEXT_BODY),
                        colors.text,
                        modes.left() - rect.left() - 70.0,
                    );
                    if response.on_hover_text(sites(&used.sites)).clicked() {
                        self.insight.pin = Some(used.number);
                        jump = used.sites.first().map(|site| (site.path.clone(), site.line));
                    }
                }
                if !report.unresolved.is_empty() {
                    ui.add_space(SPACE_MD);
                    caption(ui, "Decided while running");
                    hint(ui, "These calls use a variable, so Kiln cannot tell which pin they touch.");
                    ui.add_space(SPACE_XS);
                    for site in &report.unresolved {
                        let text = format!("{}({})", site.call, site.pin);
                        let place = format!("{}:{}", site.path, site.line);
                        if crate::views::menu_row(ui, &text, &place, false) {
                            jump = Some((site.path.clone(), site.line));
                        }
                    }
                }
                ui.add_space(SPACE_MD);
            });
        self.insight.pins = report;
        if let Some((path, line)) = jump {
            self.go_to_symbol(&path, line);
        }
    }

    pub(crate) fn show_memory(&mut self, ui: &mut Ui) {
        if self.insight.memory.is_none() && !self.insight.reading_memory && !self.busy {
            if let Some(registry) = self.registry.clone() {
                self.sync_target();
                self.insight.reading_memory = true;
                let (epoch, sender) = (self.insight.epoch, self.message_tx.clone());
                self.handle.spawn_blocking(move || {
                    let memory = registry.memory().map_err(|error| error.to_string());
                    let _ = sender.send(AppMessage::Insight(epoch, Found::Memory(memory)));
                });
            }
        }
        let colors = palette(self.settings.theme);
        let mut verify = false;
        let mut jump = None;
        match &self.insight.memory {
            Some(Ok(map)) => {
                let size = self.last_build.as_ref().map(|build| &build.size);
                let (area, limit) = if self.insight.ram {
                    (Area::Ram, size.and_then(|size| size.ram_total))
                } else {
                    (Area::Flash, size.and_then(|size| size.flash_total))
                };
                // Link-time optimisation often folds both into `main`.
                let inlined = !map
                    .items
                    .iter()
                    .any(|item| short_name(&item.name) == "loop");
                let names: HashSet<&str> = self
                    .insight
                    .symbols
                    .iter()
                    .map(|symbol| symbol.name.as_str())
                    .collect();
                jump = memory_view(
                    ui,
                    &colors,
                    map,
                    area,
                    limit,
                    &mut self.insight.ram,
                    |name| is_own(name, &names, inlined),
                );
            }
            Some(Err(_)) if !self.busy => {
                verify = empty_state(
                    ui,
                    Icon::Boards,
                    "No firmware to look at yet",
                    "Verify the project, then see what fills its flash and RAM.",
                    Some("Verify"),
                );
            }
            _ => {
                empty_state(ui, Icon::Boards, "Reading the firmware…", "", None);
            }
        }
        if verify {
            self.run_build(false);
        }
        if let Some(name) = jump {
            let name = if name == "main" { "loop".into() } else { name };
            let found = definitions(&self.insight.sources, &name);
            if let Some(symbol) = found.first() {
                self.go_to_symbol(&symbol.path, symbol.line);
            }
        }
    }

    /// What a crash report means: beside the log it came from when there is
    /// room, above it otherwise.
    pub(crate) fn crash_card(&mut self, ui: &mut Ui) {
        if self.insight.crash.is_none() {
            return;
        }
        if ui.available_width() < 520.0 {
            self.crash_report(ui, false);
            return;
        }
        egui::Panel::right("crash")
            .default_size(ui.available_width() * 0.42)
            .resizable(true)
            .show_separator_line(false)
            .frame(Frame::new())
            .show(ui, |ui| self.crash_report(ui, true));
    }

    fn crash_report(&mut self, ui: &mut Ui, beside: bool) {
        let colors = palette(self.settings.theme);
        let Some(crash) = self.insight.crash.take() else {
            return;
        };
        let (mut keep, mut jump, mut ask) = (true, None, false);
        Frame::new()
            .fill(
                colors
                    .error
                    .gamma_multiply(if colors.is_dark() { 0.12 } else { 0.07 }),
            )
            .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if beside {
                    ui.set_min_height(ui.available_height());
                }
                let room = if beside {
                    ui.available_height()
                } else {
                    (ui.available_height() * 0.6).max(60.0)
                };
                ScrollArea::vertical()
                    .id_salt("crash-report")
                    .max_height(room)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&crash.reason)
                                    .font(semibold(TEXT_BODY))
                                    .color(colors.text),
                            );
                            let layout = egui::Layout::right_to_left(egui::Align::Center);
                            ui.with_layout(layout, |ui| {
                                keep = !icon_button(ui, Icon::Close, false, "Dismiss").clicked();
                                ask = text_button(ui, "Ask assistant", ButtonKind::Quiet, true)
                                    .clicked();
                            });
                        });
                        ui.add(
                            Label::new(
                                RichText::new(&crash.meaning)
                                    .size(TEXT_SMALL)
                                    .color(colors.text_secondary),
                            )
                            .wrap(),
                        );
                        if let Some(reason) = &crash.unresolved {
                            hint(ui, reason);
                        }
                        // Without names there is nothing to choose between.
                        if crash.unresolved.is_some() {
                            return;
                        }
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            for (index, frame) in crash.frames.iter().enumerate() {
                                let name = frame.function.as_deref().unwrap_or("unknown function");
                                let place = match (&frame.path, frame.line) {
                                    (Some(path), Some(line)) => format!("{path}:{line}"),
                                    _ => format!("0x{:08x}", frame.address),
                                };
                                ui.push_id(index, |ui| {
                                    if crate::views::menu_row(ui, name, &place, false) {
                                        jump = frame.path.clone().zip(frame.line);
                                    }
                                });
                            }
                        });
                    });
            });
        if keep {
            self.insight.crash = Some(crash);
        }
        if ask {
            self.ask_assistant(
                kiln_agent::AgentMode::Ask,
                "The board crashed. Explain the crash in the serial output and how to fix it.",
            );
        }
        if let Some((path, line)) = jump {
            self.go_to_frame(&path, line as usize);
        }
    }

    /// Crash frames name files the way the compiler saw them.
    fn go_to_frame(&mut self, path: &str, line: usize) {
        let path = path.replace('\\', "/");
        let inside = self
            .insight
            .sources
            .iter()
            .filter(|file| {
                path.strip_suffix(&file.path)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with('/'))
            })
            .max_by_key(|file| file.path.len())
            .map(|file| file.path.clone());
        match inside {
            Some(inside) => self.go_to_symbol(&inside, line),
            None => self.status = "That code is in a library or the board core".into(),
        }
    }

    pub(crate) fn run_checks(&mut self) {
        let Some(registry) = self.registry.clone() else {
            return;
        };
        self.sync_target();
        self.insight.show_checks = true;
        self.insight.checks = None;
        let (epoch, sender) = (self.insight.epoch, self.message_tx.clone());
        self.handle.spawn(async move {
            let checks = registry.doctor().await.map_err(|error| error.to_string());
            let _ = sender.send(AppMessage::Insight(epoch, Found::Checks(checks)));
        });
    }

    pub(crate) fn show_checks_dialog(&mut self, ui: &mut Ui) {
        let closed = dialog(
            ui,
            "setup-check",
            "Setup check",
            520.0,
            self,
            |ui, app| {
                let colors = app_palette(ui);
                match &app.insight.checks {
                    None => {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0).color(colors.accent));
                            ui.label("Checking the toolchain, board, port and sketch…");
                        });
                    }
                    Some(Err(error)) => {
                        ui.label(RichText::new(error).color(colors.error));
                    }
                    Some(Ok(checks)) => {
                        let mut wanted = None;
                        for check in checks {
                            if check_row(ui, &colors, check) {
                                wanted = Remedy::of(check);
                            }
                        }
                        if let Some(remedy) = wanted {
                            app.apply_remedy(remedy);
                        }
                    }
                }
            },
            |ui, app| {
                let done = app.insight.checks.is_some();
                if text_button(ui, "Check again", ButtonKind::Primary, done).clicked() {
                    app.run_checks();
                }
                if text_button(ui, "Close", ButtonKind::Secondary, true).clicked() {
                    app.insight.show_checks = false;
                }
            },
        );
        if closed {
            self.insight.show_checks = false;
        }
    }
}

/// What a button beside a failed check does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Remedy {
    InstallBoard,
    ChooseBoard,
    Preferences(crate::dialogs::SettingsPage),
    Pins,
}

impl Remedy {
    fn of(check: &Check) -> Option<Self> {
        use crate::dialogs::SettingsPage;
        if check.health == Health::Good {
            return None;
        }
        match check.name {
            "Board" if check.detail.ends_with("is not installed.") => Some(Self::InstallBoard),
            "Board" | "Port" => Some(Self::ChooseBoard),
            "Arduino CLI" | "PlatformIO" => Some(Self::Preferences(SettingsPage::Tools)),
            "Permission" => Some(Self::Preferences(SettingsPage::Build)),
            "Pins" => Some(Self::Pins),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::InstallBoard => "Install",
            Self::ChooseBoard => "Open Boards",
            Self::Preferences(_) => "Open Preferences",
            Self::Pins => "Open Pins",
        }
    }
}

impl KilnApp {
    fn apply_remedy(&mut self, remedy: Remedy) {
        self.insight.show_checks = false;
        match remedy {
            Remedy::InstallBoard => self.install_board_support(),
            Remedy::ChooseBoard => {
                self.show_activity(crate::app::Activity::Boards);
                self.refresh_boards();
            }
            Remedy::Preferences(page) => {
                self.open_settings();
                self.settings_page = page;
            }
            Remedy::Pins => self.show_activity(crate::app::Activity::Pins),
        }
    }
}

/// True when the button that helps was pressed.
fn check_row(ui: &mut Ui, colors: &Palette, check: &Check) -> bool {
    let mut pressed = false;
    let tone = match check.health {
        Health::Good => colors.success,
        Health::Attention => colors.warning,
        Health::Problem => colors.error,
    };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let (mark, _) = ui.allocate_exact_size(vec2(16.0, 20.0), Sense::hover());
        let icon = if check.health == Health::Good {
            Icon::Check
        } else {
            Icon::Warning
        };
        icons::paint_centered(ui.painter(), icon, mark.center(), 15.0, tone);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new(check.name)
                    .font(semibold(TEXT_BODY))
                    .color(colors.text),
            );
            ui.add(
                Label::new(RichText::new(&check.detail).color(colors.text_secondary))
                    .wrap()
                    .selectable(true),
            );
            if let Some(fix) = &check.fix {
                ui.add(Label::new(RichText::new(fix).color(colors.text)).wrap());
            }
            if let Some(remedy) = Remedy::of(check) {
                ui.add_space(4.0);
                pressed = text_button(ui, remedy.label(), ButtonKind::Secondary, true).clicked();
            }
            ui.add_space(SPACE_SM);
        });
    });
    pressed
}

fn rank(severity: DiagnosticSeverity) -> u8 {
    match severity {
        DiagnosticSeverity::Error => 0,
        DiagnosticSeverity::Warning => 1,
        DiagnosticSeverity::Note => 2,
    }
}

/// A letter for the kind of symbol, in the colour its name has in the code.
fn symbol_mark(ui: &Ui, kind: SymbolKind, center: egui::Pos2) {
    let colors = crate::theme::syntax_colors(crate::theme::active_theme(ui.ctx()));
    let (letter, color) = match kind {
        SymbolKind::Function => ("f", colors.function),
        SymbolKind::Type => ("T", colors.type_name),
        SymbolKind::Variable => ("v", colors.number),
        SymbolKind::Macro => ("#", colors.preprocessor),
        SymbolKind::Declaration => ("d", colors.comment),
    };
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        letter,
        FontId::monospace(TEXT_BODY),
        color,
    );
}

fn sites(sites: &[kiln_insight::pins::Site]) -> String {
    sites
        .iter()
        .take(12)
        .map(|site| format!("{}:{}  {}", site.path, site.line, site.call))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The board with its headers, each used pin named beside its pad. Returns a
/// pin that was clicked.
fn pinout(
    ui: &mut Ui,
    colors: &Palette,
    board: &'static Board,
    report: &PinReport,
    selected: Option<u8>,
) -> Option<u8> {
    const PITCH: f32 = 18.0;
    let rows = board.left.len().max(board.right.len());
    let size = vec2(ui.available_width(), rows as f32 * PITCH + 16.0);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let width = 104.0_f32.min(area.width() * 0.5);
    let body = Rect::from_center_size(area.center(), vec2(width, area.height()));
    let painter = ui.painter_at(area);
    painter.rect(
        body,
        CornerRadius::same(RADIUS_SM),
        colors.surface_active,
        Stroke::new(1.0, colors.border_strong),
        StrokeKind::Inside,
    );
    let mut clicked = None;
    for (labels, on_left) in [(board.left, true), (board.right, false)] {
        // The shorter header lines up with the end of the longer one, where
        // the pins are on most boards.
        let skip = (rows - labels.len()) as f32 * PITCH;
        for (index, label) in labels.iter().enumerate() {
            let y = body.top() + 8.0 + skip + (index as f32 + 0.5) * PITCH;
            let edge = if on_left { body.left() } else { body.right() };
            let side = if on_left { 1.0 } else { -1.0 };
            let pad = pos2(edge + side * 9.0, y);
            let number = board.number(label);
            let used =
                number.and_then(|number| report.pins.iter().find(|pin| pin.number == number));
            let issue = number.and_then(|number| {
                report
                    .issues
                    .iter()
                    .filter(|issue| issue.pin == number)
                    .min_by_key(|issue| issue.level)
            });
            let tone = match issue.and_then(|issue| severity(issue.level)) {
                Some(level) => severity_tone(level, colors),
                None if used.is_some() => colors.accent,
                None => colors.border_strong,
            };
            if number.is_some() && number == selected {
                painter.circle_stroke(pad, 6.5, Stroke::new(1.5, colors.text));
            }
            if used.is_some() {
                painter.circle_filled(pad, 4.0, tone);
            } else {
                painter.circle_stroke(pad, 3.0, Stroke::new(1.2, tone));
            }
            text_at(
                &painter,
                pad + vec2(side * 9.0, 0.0),
                if on_left {
                    Align2::LEFT_CENTER
                } else {
                    Align2::RIGHT_CENTER
                },
                label,
                FontId::monospace(10.0),
                if used.is_some() {
                    colors.text
                } else {
                    colors.muted
                },
                width / 2.0 - 18.0,
            );
            let outside = if on_left {
                Rect::from_x_y_ranges(area.left()..=body.left(), y - 9.0..=y + 9.0)
            } else {
                Rect::from_x_y_ranges(body.right()..=area.right(), y - 9.0..=y + 9.0)
            };
            if let Some(used) = used {
                let name = used.name.clone().unwrap_or_else(|| {
                    used.modes.first().cloned().unwrap_or_else(|| "used".into())
                });
                text_at(
                    &painter,
                    pos2(edge - side * 7.0, y),
                    if on_left {
                        Align2::RIGHT_CENTER
                    } else {
                        Align2::LEFT_CENTER
                    },
                    &name,
                    FontId::proportional(TEXT_META),
                    tone,
                    outside.width() - 9.0,
                );
            }
            let Some(number) = number else {
                continue;
            };
            let hit = outside.union(Rect::from_center_size(pad, vec2(18.0, PITCH)));
            let sense = if used.is_some() {
                Sense::click()
            } else {
                Sense::hover()
            };
            let id = ui.scope_id().with(("pin", on_left, index));
            let response = ui.interact(hit, id, sense).on_hover_ui(|ui| {
                ui.label(RichText::new(about_pin(board, number, label)).color(colors.text));
                if let Some(used) = used {
                    ui.label(
                        RichText::new(sites(&used.sites))
                            .font(FontId::monospace(TEXT_META))
                            .color(colors.text_secondary),
                    );
                }
                if let Some(issue) = issue {
                    ui.label(RichText::new(&issue.message).color(tone));
                }
            });
            if response.clicked() {
                clicked = Some(number);
            }
            if used.is_some() {
                crate::components::focus_ring(ui, hit, &response);
                let name = format!("Pin {label}");
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone())
                });
            }
        }
    }
    clicked
}

/// One line on what a pin can do, such as "Pin 3: PWM, interrupt".
fn about_pin(board: &Board, number: u8, label: &str) -> String {
    let can = board.abilities(number);
    let mut words = Vec::new();
    for (on, word) in [
        (can.pwm, "PWM"),
        (can.analog, "analog input"),
        (can.interrupt, "interrupt"),
        (can.input_only, "input only"),
        (can.boot, "read at start-up"),
        (can.flash, "wired to the flash chip"),
    ] {
        if on {
            words.push(word);
        }
    }
    words.extend(can.role);
    if words.is_empty() {
        format!("Pin {label}: digital")
    } else {
        format!("Pin {label}: {}", words.join(", "))
    }
}

/// `Motor::begin(int)` is `begin`, the way the outline names it.
fn short_name(name: &str) -> &str {
    let name = name.split(['(', '<']).next().unwrap_or(name);
    name.rsplit("::").next().unwrap_or(name).trim()
}

/// Whether the project defines this firmware symbol. A method belongs to the
/// project when its class does: many libraries have a `begin` too.
fn is_own(name: &str, names: &HashSet<&str>, inlined: bool) -> bool {
    let path = name.split(['(', '<']).next().unwrap_or(name).trim();
    match path.rsplit("::").nth(1) {
        Some(class) => names.contains(class),
        None => names.contains(path) || (inlined && path == "main"),
    }
}

fn bytes(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A map of one kind of memory beside the list of what is in it. Returns the
/// name of one of the user's own symbols when it is clicked.
fn memory_view(
    ui: &mut Ui,
    colors: &Palette,
    map: &MemoryMap,
    area: Area,
    limit: Option<u64>,
    ram: &mut bool,
    own: impl Fn(&str) -> bool,
) -> Option<String> {
    let total = map.total(area);
    let mut jump = None;
    Frame::new()
        .inner_margin(Margin::symmetric(SPACE_MD as i8, SPACE_SM as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE_MD;
                segmented_accent(ui, &[(false, "Flash"), (true, "RAM")], ram);
                let used = match limit {
                    Some(limit) if limit > 0 => format!(
                        "{} of {} bytes, {}%",
                        bytes(total),
                        bytes(limit),
                        // Rounded down, as compilers report it.
                        total * 100 / limit
                    ),
                    _ => format!("{} bytes", bytes(total)),
                };
                ui.label(RichText::new(used).color(colors.text));
                for (tone, label) in [
                    (colors.accent, "Your code"),
                    (colors.muted, "Core and libraries"),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        led(ui, tone);
                        hint(ui, label);
                    });
                }
            });
            ui.add_space(SPACE_SM);
            let items: Vec<(&str, u64)> = map
                .in_area(area)
                .map(|item| (item.name.as_str(), item.size))
                .collect();
            let area = ui.available_rect_before_wrap();
            let split = area.left() + area.width() * 0.55;
            let picture = area.with_max_x(split - SPACE_SM);

            let mut tiles: Vec<(&str, u64)> = items.iter().take(48).copied().collect();
            let shown: u64 = tiles.iter().map(|tile| tile.1).sum();
            if total > shown {
                tiles.push(("everything smaller", total - shown));
            }
            tiles.sort_by_key(|tile| std::cmp::Reverse(tile.1));
            for ((name, size), rect) in tiles.iter().zip(tile(&tiles, picture)) {
                let mine = own(name);
                let rect = rect.shrink(1.0);
                if rect.width() < 1.0 || rect.height() < 1.0 {
                    continue;
                }
                let id = ui.scope_id().with(("tile", *name, *size));
                let response = ui
                    .interact(rect, id, if mine { Sense::click() } else { Sense::hover() })
                    .on_hover_text(format!("{name}\n{} bytes", bytes(*size)));
                let fill = match (mine, response.hovered()) {
                    (true, false) => colors.accent,
                    (true, true) => colors.accent_hover,
                    (false, false) => colors.surface_active,
                    (false, true) => colors.border_strong,
                };
                let corner = CornerRadius::same(RADIUS_XS);
                ui.painter().rect_filled(rect, corner, fill);
                if rect.width() > 44.0 && rect.height() > 16.0 {
                    text_at(
                        ui.painter(),
                        rect.left_top() + vec2(6.0, 9.0),
                        Align2::LEFT_CENTER,
                        short_name(name),
                        FontId::proportional(TEXT_META),
                        if mine { colors.on_accent } else { colors.text },
                        rect.width() - 10.0,
                    );
                }
                if response.clicked() {
                    jump = Some(short_name(name).to_owned());
                }
            }

            let mut side = ui.new_child(egui::UiBuilder::new().max_rect(area.with_min_x(split)));
            let list = ScrollArea::vertical()
                .id_salt("memory-list")
                .auto_shrink([false, false]);
            virtual_rows(&mut side, list, 24.0, items.len(), |ui, range| {
                for (name, size) in &items[range] {
                    let mine = own(name);
                    let (rect, response) = list_row(ui, 24.0, false, name);
                    let y = rect.center().y;
                    let number = text_at(
                        ui.painter(),
                        pos2(rect.right() - 8.0, y),
                        Align2::RIGHT_CENTER,
                        &bytes(*size),
                        FontId::monospace(TEXT_SMALL),
                        colors.text_secondary,
                        80.0,
                    );
                    text_at(
                        ui.painter(),
                        pos2(rect.left() + 8.0, y),
                        Align2::LEFT_CENTER,
                        name,
                        FontId::monospace(TEXT_SMALL),
                        if mine { colors.accent } else { colors.text },
                        number.left() - rect.left() - 18.0,
                    );
                    if mine && response.on_hover_text("Go to its definition").clicked() {
                        jump = Some(short_name(name).to_owned());
                    }
                }
            });
            ui.advance_cursor_after_rect(area);
        });
    jump
}

/// Divide `area` among sizes by halving it along its longer side, which keeps
/// tiles close to square. Sizes come largest first.
fn tile(sizes: &[(&str, u64)], area: Rect) -> Vec<Rect> {
    if sizes.len() < 2 {
        return vec![area; sizes.len()];
    }
    let total: u64 = sizes.iter().map(|size| size.1).sum();
    let mut first = sizes[0].1;
    let mut cut = 1;
    while cut < sizes.len() - 1 && (first + sizes[cut].1) * 2 <= total {
        first += sizes[cut].1;
        cut += 1;
    }
    let share = first as f32 / total.max(1) as f32;
    let (a, b) = if area.width() >= area.height() {
        let x = area.left() + area.width() * share;
        (area.with_max_x(x), area.with_min_x(x))
    } else {
        let y = area.top() + area.height() * share;
        (area.with_max_y(y), area.with_min_y(y))
    };
    let mut tiles = tile(&sizes[..cut], a);
    tiles.extend(tile(&sizes[cut..], b));
    tiles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_area_in_proportion() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(300.0, 100.0));
        let sizes = [("a", 500), ("b", 300), ("c", 150), ("d", 50)];
        let tiles = tile(&sizes, area);
        assert_eq!(tiles.len(), 4);
        for ((_, size), rect) in sizes.iter().zip(&tiles) {
            let expected = area.area() * *size as f32 / 1000.0;
            assert!((rect.area() - expected).abs() < 1.0);
            assert!(area.expand(0.1).contains_rect(*rect));
        }
        assert!(tile(&[], area).is_empty());
    }

    #[test]
    fn firmware_names_match_the_outline() {
        assert_eq!(short_name("Motor::begin(int, char const*)"), "begin");
        assert_eq!(short_name("loop"), "loop");
        assert_eq!(short_name("Ring<unsigned char>::push()"), "Ring");
        let names = HashSet::from(["Motor", "begin", "loop"]);
        assert!(is_own("Motor::begin(int)", &names, false));
        assert!(!is_own("TwoWire::begin()", &names, false));
        assert!(is_own("loop", &names, false) && !is_own("main", &names, false));
        assert!(is_own("main", &names, true));
        assert_eq!(bytes(1_234_567), "1,234,567");
        assert_eq!(bytes(999), "999");
    }
}

#[test]
fn every_failed_check_offers_the_button_that_helps() {
    use crate::dialogs::SettingsPage;
    let of = |name, detail: &str, health| {
        Remedy::of(&Check {
            name,
            health,
            detail: detail.into(),
            fix: None,
        })
    };
    let bad = Health::Problem;
    let missing = "Support for x is not installed.";
    assert_eq!(of("Board", missing, bad), Some(Remedy::InstallBoard));
    assert_eq!(of("Board", "None", bad), Some(Remedy::ChooseBoard));
    assert_eq!(of("Port", "", Health::Attention), Some(Remedy::ChooseBoard));
    let tools = Some(Remedy::Preferences(SettingsPage::Tools));
    assert_eq!(of("Arduino CLI", "", bad), tools);
    assert_eq!(of("Sketch", "", bad), None);
    assert_eq!(of("Board", "", Health::Good), None);
}
