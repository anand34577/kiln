//! The language server behind the editor: clangd, when it is installed. Without
//! it the built-in completion, outline and search do their work alone.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant},
};

use kiln_build::{BuildRequest, CompileDatabase, DiagnosticSeverity, Target};
use kiln_lsp::{Client, Event, ItemKind, Launch, Severity};
use regex::Regex;

use crate::{
    app::{AppMessage, KilnApp},
    completion::{Candidate, Kind, Word},
    insight::Problem,
};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Phase {
    #[default]
    Off,
    /// Asking the toolchain how the files are compiled.
    Preparing,
    Starting,
    Ready,
    Failed(String),
}

pub(crate) enum LanguageNews {
    Database(Result<CompileDatabase, String>),
    Event(Event),
}

#[derive(Default)]
struct Hover {
    /// The file and the name the pointer rests on, by its first character.
    place: Option<(PathBuf, usize)>,
    since: Option<Instant>,
    asked: Option<u64>,
    text: Option<String>,
}

#[derive(Default)]
pub(crate) struct LanguageServer {
    epoch: u64,
    phase: Phase,
    client: Option<Client>,
    /// The board and the includes the commands were made for.
    target: Option<Target>,
    includes: Vec<String>,
    /// Problems by project file.
    found: HashMap<PathBuf, Vec<kiln_lsp::Diagnostic>>,
    /// The request under way and the word it is about.
    asked: Option<(u64, usize, String)>,
    /// The word that was asked about last, so it is asked about once.
    asked_for: Option<(usize, String)>,
    /// Where the items below belong.
    items_for: Option<(PathBuf, usize)>,
    items: Vec<Candidate>,
    hover: Hover,
    definition: Option<(u64, PathBuf, usize)>,
    formatting: Option<(u64, String)>,
    /// The formatting was asked for by a save, which is repeated after it.
    save_after: bool,
}

impl LanguageServer {
    pub(crate) fn restarted(&self) -> Self {
        Self {
            epoch: self.epoch + 1,
            ..Default::default()
        }
    }

    pub(crate) fn phase(&self) -> &Phase {
        &self.phase
    }

    pub(crate) fn ready(&self) -> bool {
        self.phase == Phase::Ready
    }
}

/// What the error about an unknown name is called, and the name in it.
static UNDECLARED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"undeclared identifier '(\w+)'").unwrap_or_else(|_| unreachable!())
});

fn is_code(path: &Path) -> bool {
    let kind = path.extension().and_then(|kind| kind.to_str());
    matches!(
        kind,
        Some("ino" | "pde" | "c" | "cc" | "cpp" | "cxx" | "h" | "hh" | "hpp")
    )
}

/// The name around a character position and where it starts.
pub(crate) fn name_at(text: &str, at: usize) -> Option<(String, usize)> {
    let part = |c: &char| c.is_alphanumeric() || *c == '_';
    let end = crate::editor::byte_at(text, at);
    let before: String = text[..end].chars().rev().take_while(part).collect();
    let after: String = text[end..].chars().take_while(part).collect();
    let name: String = before.chars().rev().chain(after.chars()).collect();
    let starts = name.chars().next().is_some_and(|c| !c.is_ascii_digit());
    starts.then(|| (name, at - before.chars().count()))
}

impl KilnApp {
    fn include_lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .insight
            .sources()
            .iter()
            .flat_map(|file| file.text.lines())
            .map(str::trim)
            .filter(|line| line.starts_with("#include"))
            .map(str::to_owned)
            .collect();
        lines.sort();
        lines.dedup();
        lines
    }

    /// Start the server when it can help, and keep it up to date.
    pub(crate) fn tick_language(&mut self, context: &egui::Context) {
        if self
            .project
            .as_ref()
            .is_some_and(|p| p.kind() == kiln_project::ProjectKind::MicroPython)
        {
            return;
        }
        let target = self.current_target().ok();
        let running = !matches!(self.language.phase, Phase::Off | Phase::Failed(_));
        let moved = self.language.target.is_some() && self.language.target != target;
        if moved && !self.busy {
            self.language = self.language.restarted();
        } else if self.language.phase == Phase::Off && self.language.target.is_none() {
            self.start_language_server();
        }
        if running {
            context.request_repaint_after(Duration::from_millis(120));
        }
        self.tell_language_server();
    }

    /// Hand over the active file and forget closed ones.
    fn tell_language_server(&mut self) {
        let (Some(client), Some(project)) = (&self.language.client, &self.project) else {
            return;
        };
        let open: HashSet<PathBuf> = self
            .open_paths()
            .into_iter()
            .map(|path| project.root().join(path))
            .collect();
        client.keep_only(&open);
        if let Some(path) = self.active_file.as_ref().filter(|path| is_code(path)) {
            client.update(&project.root().join(path), &self.editor_text);
        }
    }

    fn start_language_server(&mut self) {
        if !self.settings.use_language_server || self.busy {
            return;
        }
        let found = self
            .tools
            .iter()
            .any(|tool| tool.0 == crate::app::LANGUAGE_SERVER && tool.2.is_some());
        let (Some(project), Some(registry), Ok(target), true) = (
            self.project.clone(),
            self.registry.clone(),
            self.current_target(),
            found,
        ) else {
            return;
        };
        let Some(backend) = registry.backends().for_project(&project) else {
            return;
        };
        if !backend.builds_allowed() {
            return;
        }
        let mut request = BuildRequest::new(project.root().to_path_buf(), target.clone());
        request.build_dir = kiln_build::work_folder(project.root()).join("lsp");
        self.language.target = Some(target);
        self.language.includes = self.include_lines();
        self.language.phase = Phase::Preparing;
        let epoch = self.language.epoch;
        let sender = self.message_tx.clone();
        self.handle.spawn(async move {
            let made = backend.compile_db(&request).await;
            let made = made.map_err(|error| error.to_string());
            let _ = sender.send(AppMessage::Language(epoch, LanguageNews::Database(made)));
        });
    }

    /// Start over, for example after installing a library.
    pub(crate) fn restart_language_server(&mut self) {
        self.language = self.language.restarted();
        let found = self
            .tools
            .iter()
            .any(|tool| tool.0 == crate::app::LANGUAGE_SERVER && tool.2.is_some());
        self.status = if found {
            "Reading the project again…".into()
        } else {
            "clangd was not found. Set its path in Preferences, under Tools".into()
        };
    }

    /// After a build: a new library changes how the files are compiled.
    pub(crate) fn follow_includes(&mut self) {
        let stale = match self.language.phase {
            Phase::Ready => self.language.includes != self.include_lines(),
            Phase::Failed(_) => true,
            _ => false,
        };
        if stale {
            self.language = self.language.restarted();
        }
    }

    pub(crate) fn language_news(&mut self, epoch: u64, news: LanguageNews) {
        if epoch != self.language.epoch {
            return;
        }
        match news {
            LanguageNews::Database(Ok(database)) => self.launch_language_server(&database),
            LanguageNews::Database(Err(error)) => {
                tracing::info!(%error, "no compile commands for the language server");
                self.language.phase = Phase::Failed(error);
            }
            LanguageNews::Event(event) => self.language_event(event),
        }
    }

    fn launch_language_server(&mut self, database: &CompileDatabase) {
        let Some(project) = &self.project else { return };
        let program = self
            .tools
            .iter()
            .find(|tool| tool.0 == crate::app::LANGUAGE_SERVER)
            .and_then(|tool| tool.2.clone());
        let Some(program) = program else { return };
        // It may ask exactly these compilers, which builds run anyway, for
        // their header folders.
        let compilers: Vec<String> = database
            .compilers
            .iter()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect();
        let launch = Launch {
            program,
            args: vec![
                format!("--compile-commands-dir={}", database.folder.display()),
                format!("--query-driver={}", compilers.join(",")),
                "--header-insertion=never".into(),
                "--limit-results=60".into(),
                "--fallback-style=Google".into(),
                "--log=error".into(),
                "-j=2".into(),
            ],
            root: project.root().to_path_buf(),
        };
        let epoch = self.language.epoch;
        let sender = self.message_tx.clone();
        let started = Client::start(&launch, move |event| {
            let _ = sender.send(AppMessage::Language(epoch, LanguageNews::Event(event)));
        });
        match started {
            Ok(client) => {
                self.language.client = Some(client);
                self.language.phase = Phase::Starting;
            }
            Err(error) => self.language.phase = Phase::Failed(error.to_string()),
        }
    }

    fn inside_project(&self, path: &Path) -> Option<PathBuf> {
        let inside = path.strip_prefix(self.project.as_ref()?.root()).ok()?;
        Some(inside.components().collect())
    }

    fn language_event(&mut self, event: Event) {
        match event {
            Event::Ready => self.language.phase = Phase::Ready,
            Event::Diagnostics(path, found) => {
                if let Some(path) = self.inside_project(&path) {
                    self.language.found.insert(path, found);
                }
            }
            Event::Completion(id, items) => {
                let Some((asked, start, _)) = &self.language.asked else {
                    return;
                };
                if *asked != id {
                    return;
                }
                let start = *start;
                self.language.asked = None;
                self.language.items_for = self.active_file.clone().map(|path| (path, start));
                self.language.items = items.into_iter().map(candidate).collect();
            }
            Event::Hover(id, text) => {
                if self.language.hover.asked == Some(id) {
                    self.language.hover.text = text;
                }
            }
            Event::Definition(id, places) => self.defined_at(id, &places),
            Event::Formatting(id, _, edits) => {
                let Some((asked, text)) = self.language.formatting.take() else {
                    return;
                };
                let save = std::mem::take(&mut self.language.save_after);
                if save && (asked != id || text != self.editor_text) {
                    // The file is saved as it was, and typing goes on.
                    return;
                }
                if asked != id || text != self.editor_text {
                    self.status = "The text changed while it was being formatted".into();
                    return;
                }
                let own_style = self.project.as_ref().is_some_and(|project| {
                    [".clang-format", "_clang-format"]
                        .iter()
                        .any(|name| project.root().join(name).is_file())
                });
                let edits: Vec<_> = edits
                    .into_iter()
                    .filter(|edit| own_style || !touches_includes(&text, edit))
                    .collect();
                let tidy = kiln_lsp::apply(&text, &edits);
                if tidy == text && save {
                    return;
                }
                if tidy == text {
                    self.status = "Already formatted".into();
                    return;
                }
                let line = self.cursor_line;
                self.editor_text = tidy;
                self.follow_edit(&text);
                self.commit_editor_text();
                self.pending_jump = Some((line, 1));
                if save {
                    self.save_now();
                } else {
                    self.status = "Formatted".into();
                }
            }
            Event::Refused(id, error) => {
                let formatting = self.language.formatting.take_if(|(asked, _)| *asked == id);
                if formatting.is_some() {
                    self.error = Some(format!("Could not format this file: {error}"));
                }
                if self.language.definition.take_if(|d| d.0 == id).is_some() {
                    self.find_definition_by_name();
                }
                self.language.asked.take_if(|asked| asked.0 == id);
            }
            Event::Ended => {
                self.language.client = None;
                self.language.found.clear();
                self.language.phase = Phase::Failed("clangd stopped".into());
            }
        }
    }

    /// Problems the server sees that the last build did not report.
    pub(crate) fn language_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        for (path, found) in &self.language.found {
            let sketch = matches!(
                path.extension().and_then(|kind| kind.to_str()),
                Some("ino" | "pde")
            );
            for diagnostic in found {
                // About flags that only the board's own compiler knows.
                if diagnostic.code.starts_with("drv_") {
                    continue;
                }
                let severity = match diagnostic.severity {
                    Severity::Error => DiagnosticSeverity::Error,
                    Severity::Warning => DiagnosticSeverity::Warning,
                    Severity::Hint => continue,
                };
                // Arduino declares a sketch's functions before its first line.
                let ours = UNDECLARED
                    .captures(&diagnostic.message)
                    .is_some_and(|name| self.insight.symbols.iter().any(|s| s.name == name[1]));
                if sketch && ours {
                    continue;
                }
                problems.push(Problem {
                    severity,
                    message: headline(&diagnostic.message),
                    path: Some(path.clone()),
                    line: diagnostic.line,
                    column: diagnostic.column,
                    explanation: None,
                });
            }
        }
        problems
    }

    /// Ask for what fits the word at the caret, once per change of the word.
    pub(crate) fn ask_completion(&mut self, text: &str, word: &Word) {
        let (Some(client), Some(project), Some(path)) = (
            self.language
                .client
                .as_ref()
                .filter(|_| self.language.ready()),
            &self.project,
            &self.active_file,
        ) else {
            return;
        };
        if !is_code(path) {
            return;
        }
        let about = Some((word.start, word.prefix.clone()));
        if self.language.asked_for == about {
            return;
        }
        let path = project.root().join(path);
        client.update(&path, text);
        let caret = word.start + word.prefix.chars().count();
        let before = &text[..crate::editor::byte_at(text, caret)];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or_default();
        let id = client.complete(&path, line, column.chars().count() + 1);
        self.language.asked = Some((id, word.start, word.prefix.clone()));
        self.language.asked_for = about;
    }

    /// The list was closed; the next word is a new question.
    pub(crate) fn forget_completion(&mut self) {
        self.language.asked_for = None;
        self.language.items_for = None;
    }

    /// What the server suggested for this word, or nothing when it has not.
    pub(crate) fn server_suggestions(&self, word: &Word) -> Vec<Candidate> {
        let here = self.active_file.as_ref();
        if !matches!(&self.language.items_for, Some((path, start))
            if Some(path) == here && *start == word.start)
        {
            return Vec::new();
        }
        let needle = word.prefix.to_lowercase();
        let fits = |item: &&Candidate| {
            let name = crate::completion::bare(&item.text);
            name.to_lowercase().starts_with(&needle) && name != word.prefix
        };
        let mut items: Vec<Candidate> = self.language.items.iter().filter(fits).cloned().collect();
        items.sort_by_key(|item| !item.text.starts_with(&word.prefix));
        items.truncate(24);
        items
    }

    /// Follow the pointer over the code. Returns what to say about the name
    /// under it.
    pub(crate) fn hover(&mut self, name: Option<(String, usize)>, text: &str) -> Option<String> {
        let place = name
            .as_ref()
            .and_then(|(_, at)| Some((self.active_file.clone()?, *at)));
        if place != self.language.hover.place {
            self.language.hover = Hover {
                since: place.is_some().then(Instant::now),
                place,
                ..Default::default()
            };
        }
        let (name, at) = name?;
        if self.language.hover.since?.elapsed() < Duration::from_millis(450) {
            return None;
        }
        // While the program is stopped, its value says more than its type.
        if let Some(value) = self.debug.value_of(&name) {
            return Some(format!("{name} = {value}"));
        }
        if self.language.hover.asked.is_none() && self.language.ready() {
            let path = self.active_file.as_ref().filter(|path| is_code(path))?;
            let path = self.project.as_ref()?.root().join(path);
            let before: String = text.chars().take(at).collect();
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().unwrap_or_default();
            let column = column.chars().count() + 1;
            let client = self.language.client.as_ref()?;
            self.language.hover.asked = Some(client.hover(&path, line, column));
        }
        self.language.hover.text.clone()
    }

    /// Ask where the name at the caret is defined. False without a server.
    pub(crate) fn ask_definition(&mut self) -> bool {
        let (Some(client), Some(project), Some(path)) = (
            self.language
                .client
                .as_ref()
                .filter(|_| self.language.ready()),
            &self.project,
            &self.active_file,
        ) else {
            return false;
        };
        if !is_code(path) {
            return false;
        }
        let whole = project.root().join(path);
        let id = client.definition(&whole, self.cursor_line, self.cursor_column);
        self.language.definition = Some((id, path.clone(), self.cursor_line));
        true
    }

    fn defined_at(&mut self, id: u64, places: &[kiln_lsp::Location]) {
        let Some((_, from, line)) = self.language.definition.take_if(|asked| asked.0 == id) else {
            return;
        };
        let Some(place) = places.first() else {
            self.find_definition_by_name();
            return;
        };
        match self.inside_project(&place.path) {
            Some(path) if path == from && place.line == line => self.find_definition_by_name(),
            Some(path) => {
                self.status = format!("Defined in {}", path.display());
                self.go_to(path, place.line, place.column);
            }
            None => {
                self.status = format!("Defined in {}, line {}", place.path.display(), place.line);
            }
        }
    }

    /// Tidy the file that was just saved, if the user wants that.
    pub(crate) fn format_saved(&mut self) {
        let code = self.active_file.as_deref().is_some_and(is_code);
        if self.settings.format_on_save && code && self.language.ready() {
            let status = std::mem::take(&mut self.status);
            self.format_file();
            self.language.save_after = self.language.formatting.is_some();
            self.status = status;
        }
    }

    pub(crate) fn format_file(&mut self) {
        let ready = self.language.ready();
        let (Some(client), Some(project), Some(path)) = (
            self.language.client.as_ref().filter(|_| ready),
            &self.project,
            self.active_file.as_ref().filter(|path| is_code(path)),
        ) else {
            self.error = Some(match &self.language.phase {
                Phase::Ready => "Only C and C++ files can be formatted.".into(),
                Phase::Preparing | Phase::Starting => "clangd is still starting.".into(),
                Phase::Failed(error) => format!("Formatting needs clangd, which failed: {error}"),
                Phase::Off => {
                    "Formatting needs clangd. Install it, or set its path in Preferences, under Tools."
                        .into()
                }
            });
            return;
        };
        let path = project.root().join(path);
        client.update(&path, &self.editor_text);
        self.language.formatting = Some((client.format(&path, 2), self.editor_text.clone()));
        self.status = "Formatting…".into();
    }
}

/// The first line, without notes about places and fixes.
fn headline(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default();
    line.trim_end_matches("(fix available)")
        .trim_end_matches("(fixes available)")
        .trim_end()
        .to_owned()
}

/// The order of includes can matter to Arduino libraries, so it only changes
/// when the project itself asks for a style.
fn touches_includes(text: &str, edit: &kiln_lsp::TextEdit) -> bool {
    let mut start = 0;
    text.split_inclusive('\n').any(|line| {
        let end = start + line.chars().count();
        let touched = edit.start < end && edit.end >= start;
        start = end;
        touched && line.trim_start().starts_with("#include")
    })
}

fn candidate(item: kiln_lsp::Item) -> Candidate {
    let kind = match item.kind {
        ItemKind::Function => Kind::Function,
        ItemKind::Constant | ItemKind::Keyword => Kind::Constant,
        ItemKind::Type => Kind::Object,
        ItemKind::Variable | ItemKind::Other => Kind::Word,
    };
    let insert = if kind != Kind::Function || item.insert.contains('(') {
        format!("{}$0", item.insert)
    } else if item.label.contains("()") {
        format!("{}()$0", item.insert)
    } else {
        format!("{}($0)", item.insert)
    };
    Candidate {
        text: item.label,
        insert,
        detail: item.detail.into(),
        kind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_leaves_includes_alone() {
        let text = "#include <B.h>\n#include <A.h>\nint  x;\n";
        let edit = |start, end| kiln_lsp::TextEdit {
            start,
            end,
            text: String::new(),
        };
        assert!(touches_includes(text, &edit(14, 15)));
        assert!(touches_includes(text, &edit(0, 29)));
        assert!(!touches_includes(text, &edit(33, 34)));
    }

    #[test]
    fn a_problem_is_one_line_long() {
        let message = "Unknown name; did you mean 'x'? (fix available)\n\na.h:1:2: note";
        assert_eq!(headline(message), "Unknown name; did you mean 'x'?");
        assert_eq!(name_at("a = speed2 + 1", 6), Some(("speed2".into(), 4)));
        assert_eq!(name_at("a = 12", 5), None);
    }
}
