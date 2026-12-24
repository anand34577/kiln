//! Version control: what changed, staging, commits, branches, and the marks in
//! the editor's gutter. Git itself runs away from the interface.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use egui::{
    pos2, vec2, Align, Align2, FontId, Frame, Layout, Margin, RichText, ScrollArea, Stroke,
    TextEdit, Ui,
};
use kiln_git::{Change, Commit, Entry, Repository, Status, Version};
use kiln_project::diff::{counts, hunks, line_changes, Hunk, LineChange};

use crate::{
    app::{AppMessage, KilnApp},
    components::{
        app_palette, combo, empty_state, field, icon_button, icon_button_enabled, list_row,
        segmented, submitted, text_at, text_button, ButtonKind,
    },
    dialogs::dialog,
    icons::Icon,
    theme::{
        palette, semibold, Palette, RADIUS_SM, SPACE_MD, SPACE_SM, SPACE_XS, STRIP_HEIGHT,
        TEXT_BODY, TEXT_META, TEXT_SMALL,
    },
    views::{file_mark, note, slashed},
};

const HISTORY: usize = 50;
/// How often to look for work done outside Kiln while the window is in front.
const WATCH: Duration = Duration::from_secs(3);

/// Everything the panel shows, read in one go.
#[derive(Clone, Default)]
pub(crate) struct Snapshot {
    repository: Option<Repository>,
    status: Status,
    branches: Vec<String>,
    log: Vec<Commit>,
}

/// A file compared with an earlier version, shown in place of the editor.
pub(crate) struct Comparison {
    /// From the top of the repository.
    path: String,
    staged: bool,
    hunks: Vec<Hunk>,
}

#[derive(Default)]
pub(crate) struct SourceControl {
    history_open: bool,
    /// Counts projects, so an answer about an earlier one is dropped.
    epoch: u64,
    stale: bool,
    looked: Option<Instant>,
    reading: bool,
    working: bool,
    committing: bool,
    snapshot: Option<Result<Snapshot, String>>,
    message: String,
    new_branch: Option<String>,
    pub comparison: Option<Comparison>,
    pub discarding: Option<String>,
    /// The committed text of a file: its path in the project and the text.
    base: Option<(PathBuf, Option<String>)>,
    base_asked: Option<PathBuf>,
    /// The editor text the marks were worked out for.
    marked: String,
    marks: Vec<(usize, LineChange)>,
}

pub(crate) enum GitNews {
    Snapshot(Box<Result<Snapshot, String>>),
    Done(Result<String, String>),
    Compared(Result<Comparison, String>),
    Base(PathBuf, Option<String>),
    /// Open files that another program changed and Kiln read again.
    Reloaded(Vec<PathBuf>),
}

impl SourceControl {
    pub fn restarted(&self) -> Self {
        Self {
            epoch: self.epoch + 1,
            stale: true,
            ..Default::default()
        }
    }

    pub fn touch(&mut self) {
        self.stale = true;
    }

    /// Whether a git command or a read is still under way.
    pub fn busy(&self) -> bool {
        self.reading || self.working
    }

    fn ready(&self) -> Option<&Snapshot> {
        self.snapshot.as_ref()?.as_ref().ok()
    }

    fn repository(&self) -> Option<Repository> {
        self.ready()?.repository.clone()
    }

    pub fn branch(&self) -> Option<&str> {
        let snapshot = self.ready()?;
        snapshot.repository.as_ref()?;
        Some(snapshot.status.branch.as_deref().unwrap_or("detached"))
    }

    pub fn changed_files(&self) -> usize {
        self.ready()
            .map_or(0, |snapshot| snapshot.status.entries.len())
    }
}

fn look(root: &Path) -> Result<Snapshot, String> {
    let text = |error: kiln_git::GitError| error.to_string();
    let Some(repository) = Repository::find(root).map_err(text)? else {
        return Ok(Snapshot::default());
    };
    let status = repository.status().map_err(text)?;
    let log = if status.born {
        repository.log(HISTORY).map_err(text)?
    } else {
        Vec::new()
    };
    Ok(Snapshot {
        branches: repository.branches().map_err(text)?,
        repository: Some(repository),
        status,
        log,
    })
}

/// Text as people read it: how lines end is not a change worth showing.
fn plain(text: String) -> String {
    if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text
    }
}

impl KilnApp {
    fn ask_git(&self, job: impl FnOnce() -> GitNews + Send + 'static) {
        let sender = self.message_tx.clone();
        let epoch = self.git.epoch;
        self.handle.spawn_blocking(move || {
            let _ = sender.send(AppMessage::Git(epoch, job()));
        });
    }

    /// Change something, then read everything again.
    fn run_git(
        &mut self,
        done: String,
        job: impl FnOnce(&Repository) -> kiln_git::Result<()> + Send + 'static,
    ) {
        let Some(repository) = self.git.repository() else {
            return;
        };
        if self.git.working {
            return;
        }
        self.git.working = true;
        self.ask_git(move || {
            GitNews::Done(
                job(&repository)
                    .map(|()| done)
                    .map_err(|error| error.to_string()),
            )
        });
    }

    pub(crate) fn tick_git(&mut self, context: &egui::Context) {
        let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) else {
            return;
        };
        let due = self.git.looked.is_none_or(|at| at.elapsed() >= WATCH);
        let focused = context.input(|input| input.focused);
        if due && focused && !self.agent_writing {
            self.git.looked = Some(Instant::now());
            self.git.stale = true;
            let editors = self.editors.clone();
            self.ask_git(move || {
                GitNews::Reloaded(
                    editors
                        .lock()
                        .map(|mut editors| editors.reload_changed())
                        .unwrap_or_default(),
                )
            });
        }
        if focused {
            context.request_repaint_after(WATCH);
        }
        if self.git.stale && !self.git.reading && !self.git.working {
            self.git.stale = false;
            self.git.reading = true;
            self.ask_git(move || GitNews::Snapshot(Box::new(look(&root))));
        }
        if self.git.reading || self.git.working {
            context.request_repaint_after(Duration::from_millis(60));
        }
        // The committed text behind the file in the editor.
        if self.git.base_asked != self.active_file {
            self.git.base_asked = self.active_file.clone();
            self.git.base = None;
            let named = self
                .active_file
                .clone()
                .and_then(|path| Some((self.path_from_top(&path)?, path)));
            match (named, self.git.repository()) {
                (Some((name, path)), Some(repository)) => self.ask_git(move || {
                    let text = repository.read(Version::Head, &name).ok().flatten();
                    GitNews::Base(path, text.map(plain))
                }),
                // No answer yet about where the repository is: ask again then.
                _ if self.git.snapshot.is_none() => self.git.base_asked = None,
                _ => {}
            }
        }
    }

    /// A project path as git names it, from the top of the repository.
    fn path_from_top(&self, path: &Path) -> Option<String> {
        let repository = self.git.repository()?;
        let whole = self.project.as_ref()?.root().join(path);
        Some(slashed(whole.strip_prefix(repository.root()).ok()?))
    }

    /// The other way round. `None` when the file is outside the project.
    fn in_project(&self, name: &str) -> Option<PathBuf> {
        let whole = self.git.repository()?.root().join(name);
        let path = whole.strip_prefix(self.project.as_ref()?.root()).ok()?;
        Some(path.components().collect())
    }

    pub(crate) fn git_news(&mut self, epoch: u64, news: GitNews) {
        if epoch != self.git.epoch {
            return;
        }
        match news {
            GitNews::Snapshot(snapshot) => {
                self.git.reading = false;
                let head = |git: &SourceControl| Some(git.ready()?.log.first()?.hash.clone());
                let before = head(&self.git);
                self.git.snapshot = Some(*snapshot);
                if head(&self.git) != before {
                    self.git.base_asked = None;
                }
            }
            GitNews::Done(result) => {
                self.git.working = false;
                // A refused commit keeps its message for another try.
                if std::mem::take(&mut self.git.committing) && result.is_ok() {
                    self.git.message.clear();
                }
                match result {
                    Ok(done) => {
                        self.status = done;
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
                // A switched branch or a discarded edit changes files on disk.
                self.git.looked = None;
                self.git.comparison = None;
                self.git.stale = true;
                self.refresh_files();
            }
            GitNews::Compared(Ok(comparison)) => self.git.comparison = Some(comparison),
            GitNews::Compared(Err(error)) => self.error = Some(error),
            GitNews::Base(path, text) => {
                self.git.base = Some((path, text));
                self.git.marked.clear();
                self.git.marks.clear();
            }
            GitNews::Reloaded(paths) => {
                if paths.is_empty() {
                    return;
                }
                self.status = match paths.as_slice() {
                    [path] => format!("{} changed on disk and was reloaded", slashed(path)),
                    _ => format!("{} files changed on disk and were reloaded", paths.len()),
                };
                if self
                    .active_file
                    .as_ref()
                    .is_some_and(|path| paths.contains(path))
                {
                    self.sync_active_editor();
                }
                self.insight.touch();
            }
        }
    }

    /// Changed lines of the open file since the last commit.
    pub(crate) fn gutter_changes(&mut self, text: &str) -> Vec<(usize, LineChange)> {
        let Some((path, Some(base))) = &self.git.base else {
            return Vec::new();
        };
        if self.active_file.as_ref() != Some(path) {
            return Vec::new();
        }
        if self.git.marked != text {
            self.git.marks = line_changes(base, text);
            self.git.marked = text.to_owned();
        }
        self.git.marks.clone()
    }

    fn compare(&mut self, entry: &Entry, staged: bool) {
        let Some(repository) = self.git.repository() else {
            return;
        };
        let path = entry.path.clone();
        let before = entry.old_path.clone().unwrap_or_else(|| path.clone());
        let unsaved = self
            .in_project(&path)
            .and_then(|path| self.editors.lock().ok()?.text(path));
        self.ask_git(move || {
            let read = || -> kiln_git::Result<Comparison> {
                let (from, to) = if staged {
                    (
                        repository.read(Version::Head, &before)?,
                        repository.read(Version::Staged, &path)?,
                    )
                } else {
                    let now = match unsaved {
                        Some(text) => Some(text),
                        None => match std::fs::read(repository.root().join(&path)) {
                            Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
                                kiln_git::GitError::Failed(format!("{path} is not a text file."))
                            })?),
                            Err(_) => None,
                        },
                    };
                    (repository.read(Version::Staged, &path)?, now)
                };
                let (from, to) = (
                    plain(from.unwrap_or_default()),
                    plain(to.unwrap_or_default()),
                );
                Ok(Comparison {
                    hunks: hunks(&from, &to),
                    path: path.clone(),
                    staged,
                })
            };
            GitNews::Compared(read().map_err(|error| error.to_string()))
        });
    }

    pub(crate) fn git_header(&mut self, ui: &mut Ui) {
        let idle = !self.git.working;
        if icon_button(ui, Icon::Refresh, false, "Read again").clicked() {
            self.git.looked = None;
        }
        let Some(snapshot) = self.git.ready().filter(|s| s.repository.is_some()) else {
            return;
        };
        let status = snapshot.status.clone();
        let Some(branch) = status.branch else { return };
        let push = match (&status.upstream, status.ahead) {
            (None, _) => "Push this branch to the remote".to_owned(),
            (Some(to), count) => format!("Push {count} to {to}"),
        };
        let can_push = idle && status.born && (status.upstream.is_none() || status.ahead > 0);
        if icon_button_enabled(ui, Icon::ArrowUp, false, can_push, &push).clicked() {
            let upstream = status.upstream.is_some();
            self.status = "Pushing…".into();
            self.run_git("Pushed".into(), move |git| git.push(&branch, upstream));
        }
        let pull = format!("Pull from the remote, {} behind", status.behind);
        let can_pull = idle && status.upstream.is_some();
        if icon_button_enabled(ui, Icon::ArrowDown, false, can_pull, &pull).clicked() {
            self.status = "Pulling…".into();
            self.run_git("Pulled".into(), Repository::pull);
        }
        if self.git.working || self.git.reading {
            ui.add(egui::Spinner::new().size(12.0));
        }
    }

    pub(crate) fn show_git_panel(&mut self, ui: &mut Ui) {
        let colors = palette(self.settings.theme);
        let snapshot = match &self.git.snapshot {
            None => {
                let colors = palette(self.settings.theme);
                ui.horizontal(|ui| {
                    ui.add_space(SPACE_SM);
                    ui.add(egui::Spinner::new().size(13.0).color(colors.muted));
                    ui.label(
                        RichText::new("Reading the repository…")
                            .size(TEXT_SMALL)
                            .color(colors.muted),
                    );
                });
                return;
            }
            Some(Err(error)) => {
                let error = error.clone();
                return note(ui, &error);
            }
            Some(Ok(snapshot)) => snapshot.clone(),
        };
        if snapshot.repository.is_none() {
            let create = empty_state(
                ui,
                Icon::Branch,
                "Not under version control",
                "Git keeps a history of this project, so you can see and undo every change.",
                Some("Create repository"),
            );
            if create && !self.git.working {
                if let Some(root) = self.project.as_ref().map(|p| p.root().to_path_buf()) {
                    self.git.working = true;
                    self.ask_git(move || {
                        GitNews::Done(
                            Repository::create(&root)
                                .map(|_| "Created a git repository".into())
                                .map_err(|error| error.to_string()),
                        )
                    });
                }
            }
            return;
        }
        let idle = !self.git.working;
        let status = &snapshot.status;
        let staged: Vec<&Entry> = status
            .entries
            .iter()
            .filter(|e| e.staged.is_some())
            .collect();
        let changed: Vec<&Entry> = status
            .entries
            .iter()
            .filter(|e| e.unstaged.is_some())
            .collect();

        Frame::new()
            .inner_margin(Margin::same(SPACE_SM as i8))
            .show(ui, |ui| {
                Frame::new()
                    .fill(colors.sunken)
                    .stroke(Stroke::new(1.0, colors.border))
                    .corner_radius(egui::CornerRadius::same(RADIUS_SM))
                    .inner_margin(Margin::same(SPACE_SM as i8))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        self.branch_row(ui, &snapshot, idle);
                        ui.add_space(SPACE_SM);
                        ui.horizontal_wrapped(|ui| {
                            if let Some(upstream) = &status.upstream {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(upstream)
                                            .size(TEXT_META)
                                            .monospace()
                                            .color(colors.text_secondary),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(upstream);
                                if status.ahead + status.behind != 0 {
                                    git_chip(
                                        ui,
                                        &format!("{} ahead", status.ahead),
                                        colors.secondary,
                                    );
                                    git_chip(
                                        ui,
                                        &format!("{} behind", status.behind),
                                        colors.warning,
                                    );
                                } else {
                                    git_chip(ui, "In sync", colors.success);
                                }
                            } else {
                                ui.label(
                                    RichText::new("Local branch")
                                        .size(TEXT_SMALL)
                                        .color(colors.muted),
                                );
                            }
                        });
                    });
                ui.add_space(SPACE_MD);
                segmented(
                    ui,
                    &[(false, "Changes"), (true, "History")],
                    &mut self.git.history_open,
                );
                if self.git.history_open {
                    return;
                }
                ui.add_space(SPACE_MD);
                let message = ui.add(
                    TextEdit::multiline(&mut self.git.message)
                        .hint_text(RichText::new("What changed, and why").color(colors.muted))
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(10, 6))
                        .font(FontId::proportional(TEXT_SMALL + 0.5)),
                );
                crate::components::name(ui, &message, "Commit message");
                ui.add_space(SPACE_SM);
                let everything = staged.is_empty();
                let label = if everything {
                    "Commit all"
                } else {
                    "Commit staged"
                };
                let ready =
                    idle && !self.git.message.trim().is_empty() && !status.entries.is_empty();
                ui.horizontal_wrapped(|ui| {
                    if text_button(ui, label, ButtonKind::Primary, ready).clicked() {
                        self.commit(
                            everything
                                .then(|| changed.iter().map(|entry| entry.path.clone()).collect()),
                        );
                    }
                    let (total, title) = if everything {
                        (changed.len(), "changed")
                    } else {
                        (staged.len(), "staged")
                    };
                    git_chip(
                        ui,
                        &format!("{total} {title}"),
                        if everything {
                            colors.warning
                        } else {
                            colors.success
                        },
                    );
                });
            });
        crate::components::hairline(ui);
        ui.add_space(SPACE_SM);

        ScrollArea::vertical()
            .id_salt(("git-panel", self.git.history_open))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                Frame::new()
                    .inner_margin(Margin::symmetric(6, 0))
                    .show(ui, |ui| {
                        if !self.git.history_open {
                            if status.entries.is_empty() {
                                note(ui, "No changes since the last commit.");
                            }
                            if !staged.is_empty() {
                                self.entry_list(ui, &colors, "Staged", &staged, true, idle);
                            }
                            if !changed.is_empty() {
                                self.entry_list(ui, &colors, "Unstaged", &changed, false, idle);
                            }
                            return;
                        }
                        if snapshot.log.is_empty() {
                            note(ui, "Make the first commit to start the history.");
                        }
                        // The timeline runs through every commit, oldest last,
                        // the way `git log --graph` draws the current branch.
                        let rows = snapshot.log.len();
                        for (number, commit) in snapshot.log.iter().enumerate() {
                            let (rect, response) = list_row(ui, 44.0, false, &commit.subject);
                            let x = rect.left() + 9.0;
                            let line = |top: f32, bottom: f32| {
                                ui.painter().vline(
                                    x,
                                    top..=bottom,
                                    Stroke::new(1.0, colors.border_strong),
                                );
                            };
                            if number + 1 < rows {
                                line(rect.top(), rect.bottom());
                            } else {
                                line(rect.top(), rect.center().y);
                            }
                            ui.painter().circle_filled(
                                pos2(x, rect.center().y - 8.0),
                                3.0,
                                colors.accent,
                            );
                            // What points here, such as HEAD -> main, on the
                            // right of the subject line.
                            let refs_width = if commit.refs.is_empty() {
                                0.0
                            } else {
                                let refs = ui.painter().layout_no_wrap(
                                    commit.refs.replace("origin/", ""),
                                    FontId::monospace(TEXT_META),
                                    colors.accent,
                                );
                                let width = refs.size().x + 14.0;
                                ui.painter().galley(
                                    pos2(
                                        rect.right() - 8.0 - refs.size().x,
                                        rect.center().y - 8.0 - refs.size().y / 2.0,
                                    ),
                                    refs,
                                    colors.accent,
                                );
                                width
                            };
                            text_at(
                                ui.painter(),
                                pos2(rect.left() + 20.0, rect.center().y - 8.0),
                                Align2::LEFT_CENTER,
                                &commit.subject,
                                FontId::proportional(TEXT_SMALL),
                                colors.text,
                                rect.width() - 26.0 - refs_width,
                            );
                            text_at(
                                ui.painter(),
                                pos2(rect.left() + 20.0, rect.center().y + 8.0),
                                Align2::LEFT_CENTER,
                                &format!("{}, {}", commit.author, commit.when),
                                FontId::proportional(TEXT_META),
                                colors.muted,
                                rect.width() - 26.0,
                            );
                            let hash = commit.hash.clone();
                            if response
                                .on_hover_text(format!("{hash}. Click to copy the ID."))
                                .clicked()
                            {
                                self.status = format!("Copied {hash}");
                                ui.ctx().copy_text(hash);
                            }
                        }
                    });
            });
    }

    fn branch_row(&mut self, ui: &mut Ui, snapshot: &Snapshot, idle: bool) {
        if let Some(name) = &mut self.git.new_branch {
            let (mut create, mut cancel) = (false, false);
            ui.horizontal(|ui| {
                let width = ui.available_width() - 130.0;
                let input = field(ui, name, "Branch name", width);
                create = submitted(ui, &input);
                let ready = !name.trim().is_empty() && idle;
                create |= text_button(ui, "Create", ButtonKind::Primary, ready).clicked();
                cancel = text_button(ui, "Cancel", ButtonKind::Quiet, true).clicked();
            });
            let name = name.trim().to_owned();
            if cancel {
                self.git.new_branch = None;
            } else if create && !name.is_empty() && idle {
                self.git.new_branch = None;
                let done = format!("Started branch {name}");
                self.run_git(done, move |git| git.switch(&name, true));
            }
            return;
        }
        let current = snapshot.status.branch.clone().unwrap_or_default();
        let mut chosen = None;
        ui.horizontal(|ui| {
            combo("git-branch", "Branch")
                .width((ui.available_width() - 60.0).max(80.0))
                .selected_text(if current.is_empty() {
                    "A single commit"
                } else {
                    &current
                })
                .show_ui(ui, |ui| {
                    for branch in &snapshot.branches {
                        if ui.selectable_label(*branch == current, branch).clicked() {
                            chosen = Some(branch.clone());
                        }
                    }
                });
            if icon_button(ui, Icon::Plus, false, "New branch").clicked() {
                self.git.new_branch = Some(String::new());
            }
        });
        if let Some(branch) = chosen.filter(|branch| *branch != current && idle) {
            if self.has_changes() {
                self.error = Some("Save your files before switching branches.".into());
                return;
            }
            let done = format!("Switched to {branch}");
            self.run_git(done, move |git| git.switch(&branch, false));
        }
    }

    fn commit(&mut self, stage: Option<Vec<String>>) {
        if self.has_changes() {
            self.error = Some("Some files are not saved. Save them, then commit.".into());
            return;
        }
        let message = self.git.message.trim().to_owned();
        let Some(repository) = self.git.repository() else {
            return;
        };
        self.git.working = true;
        self.git.committing = true;
        let sender = self.message_tx.clone();
        let epoch = self.git.epoch;
        self.handle.spawn_blocking(move || {
            let done = (|| {
                if let Some(paths) = &stage {
                    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
                    repository.stage(&paths)?;
                }
                repository.commit(&message)
            })();
            let news = match done {
                Ok(()) => GitNews::Done(Ok("Committed".into())),
                Err(error) => GitNews::Done(Err(error.to_string())),
            };
            let _ = sender.send(AppMessage::Git(epoch, news));
        });
    }

    fn entry_list(
        &mut self,
        ui: &mut Ui,
        colors: &Palette,
        title: &str,
        entries: &[&Entry],
        staged: bool,
        idle: bool,
    ) {
        let verb = if staged { "Unstage" } else { "Stage" };
        let born = self.git.ready().is_some_and(|s| s.status.born);
        let mut move_over: Option<Vec<String>> = None;
        ui.horizontal(|ui| {
            ui.set_height(26.0);
            ui.label(
                RichText::new(format!("{title}  {}", entries.len()))
                    .font(semibold(TEXT_SMALL))
                    .color(colors.text_secondary),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = format!("{verb} all");
                if text_button(ui, &label, ButtonKind::Quiet, idle).clicked() {
                    move_over = Some(entries.iter().map(|entry| entry.path.clone()).collect());
                }
            });
        });
        for entry in entries {
            let change = if staged { entry.staged } else { entry.unstaged };
            let Some(change) = change else { continue };
            let shown = self
                .git
                .comparison
                .as_ref()
                .is_some_and(|open| open.path == entry.path && open.staged == staged);
            let (rect, response) = list_row(ui, 26.0, shown, &entry.path);
            let hot = ui.rect_contains_pointer(rect) || response.has_focus();
            let y = rect.center().y;
            let path = Path::new(&entry.path);
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            file_mark(ui, path, pos2(rect.left() + 10.0, y));
            let label = text_at(
                ui.painter(),
                pos2(rect.left() + 22.0, y),
                Align2::LEFT_CENTER,
                &name,
                FontId::proportional(TEXT_BODY),
                colors.text,
                rect.width() - 90.0,
            );
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                text_at(
                    ui.painter(),
                    pos2(label.right() + 8.0, y),
                    Align2::LEFT_CENTER,
                    &slashed(parent),
                    FontId::proportional(TEXT_META),
                    colors.muted,
                    (rect.right() - label.right() - 84.0).max(0.0),
                );
            }
            let tone = match change {
                Change::Added | Change::Untracked => colors.success,
                Change::Deleted | Change::Conflicted => colors.error,
                _ => colors.warning,
            };
            let badge =
                egui::Rect::from_center_size(pos2(rect.right() - 12.0, y), vec2(17.0, 18.0));
            ui.painter().rect_filled(
                badge,
                egui::CornerRadius::same(RADIUS_SM),
                tone.gamma_multiply(0.17),
            );
            text_at(
                ui.painter(),
                pos2(rect.right() - 12.0, y),
                Align2::CENTER_CENTER,
                change.letter(),
                FontId::monospace(TEXT_SMALL),
                tone,
                16.0,
            );
            // Buttons sit on the row without widening it.
            let mut tools = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt((staged, &entry.path))
                    .max_rect(rect.with_max_x(rect.right() - 22.0))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            let icon = if staged { Icon::Minus } else { Icon::Plus };
            if icon_button_enabled(&mut tools, icon, false, idle, verb).clicked() {
                move_over = Some(vec![entry.path.clone()]);
            }
            if hot
                && !staged
                && !matches!(change, Change::Untracked | Change::Conflicted)
                && icon_button_enabled(&mut tools, Icon::Undo, false, idle, "Discard…").clicked()
            {
                self.git.discarding = Some(entry.path.clone());
            }
            if response.on_hover_text(change.label()).clicked() {
                self.compare(entry, staged);
            }
        }
        if let Some(paths) = move_over {
            let done = format!("{verb}d {} files", paths.len());
            self.run_git(done, move |git| {
                let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
                if staged {
                    git.unstage(&paths, born)
                } else {
                    git.stage(&paths)
                }
            });
        }
        ui.add_space(SPACE_SM);
    }

    pub(crate) fn show_discard_dialog(&mut self, ui: &mut Ui) {
        let Some(path) = self.git.discarding.clone() else {
            return;
        };
        let mut answer = None;
        let closed = dialog(
            ui,
            "discard-dialog",
            "Discard changes?",
            420.0,
            self,
            |ui, _| {
                let colors = app_palette(ui);
                ui.label(
                    RichText::new(format!(
                        "{path} goes back to its staged or last committed version. Edits that were not committed are lost for good."
                    ))
                    .color(colors.text_secondary),
                );
            },
            |ui, _| {
                if text_button(ui, "Discard changes", ButtonKind::Primary, true).clicked() {
                    answer = Some(true);
                }
                if text_button(ui, "Keep them", ButtonKind::Secondary, true).clicked() {
                    answer = Some(false);
                }
            },
        );
        match answer.or(closed.then_some(false)) {
            Some(true) => {
                self.git.discarding = None;
                let unsaved = self.in_project(&path).is_some_and(|path| {
                    self.editors
                        .lock()
                        .is_ok_and(|editors| editors.is_dirty(path))
                });
                if unsaved {
                    self.error = Some(format!(
                        "{path} also has unsaved edits. Undo or save them first."
                    ));
                    return;
                }
                let done = format!("Discarded changes in {path}");
                self.run_git(done, move |git| git.discard(&[&path]));
            }
            Some(false) => self.git.discarding = None,
            None => {}
        }
    }

    /// The comparison in place of the code editor. False when there is none.
    pub(crate) fn show_comparison(&mut self, ui: &mut Ui) -> bool {
        let Some(open) = self.git.comparison.take() else {
            return false;
        };
        let colors = palette(self.settings.theme);
        let mut close = ui.input(|input| input.key_pressed(egui::Key::Escape));
        let mut go = None;
        let (added, removed) = counts(&open.hunks);
        Frame::new()
            .fill(colors.surface)
            .inner_margin(Margin::symmetric(SPACE_MD as i8, 0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(STRIP_HEIGHT);
                    ui.label(
                        RichText::new(&open.path)
                            .font(semibold(TEXT_BODY))
                            .color(colors.text),
                    );
                    let what = if open.staged {
                        "Staged, compared with the last commit"
                    } else {
                        "Not staged yet"
                    };
                    ui.label(RichText::new(what).size(TEXT_SMALL).color(colors.muted));
                    ui.label(
                        RichText::new(format!("+{added}"))
                            .size(TEXT_SMALL)
                            .color(colors.success),
                    );
                    ui.label(
                        RichText::new(format!("−{removed}"))
                            .size(TEXT_SMALL)
                            .color(colors.error),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close |= icon_button(ui, Icon::Close, false, "Back to the code").clicked();
                        if let Some(path) = self.in_project(&open.path) {
                            if text_button(ui, "Open file", ButtonKind::Quiet, true).clicked() {
                                go = Some((path, 1));
                            }
                        }
                    });
                });
            });
        ui.painter().hline(
            ui.max_rect().x_range(),
            ui.cursor().top(),
            Stroke::new(1.0, colors.border),
        );
        ScrollArea::both()
            .id_salt(("comparison", &open.path))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if open.hunks.is_empty() {
                    note(ui, "Only line endings or file permissions differ.");
                }
                for (index, hunk) in open.hunks.iter().enumerate() {
                    ui.add_space(SPACE_SM);
                    ui.horizontal(|ui| {
                        ui.add_space(SPACE_SM);
                        let line = hunk.first_line();
                        ui.push_id(index, |ui| {
                            let label = format!("Line {line}");
                            if text_button(ui, &label, ButtonKind::Quiet, true)
                                .on_hover_text("Open the file here")
                                .clicked()
                            {
                                go = self.in_project(&open.path).map(|path| (path, line));
                            }
                        });
                    });
                    crate::review::diff_lines(ui, &colors, hunk);
                    ui.add_space(SPACE_XS);
                }
                ui.allocate_space(vec2(1.0, SPACE_MD));
            });
        match go {
            Some((path, line)) => self.go_to(path, line, 1),
            None if close => {}
            None => self.git.comparison = Some(open),
        }
        true
    }
}

fn git_chip(ui: &mut Ui, label: &str, tone: egui::Color32) {
    Frame::new()
        .fill(tone.gamma_multiply(0.16))
        .corner_radius(egui::CornerRadius::same(RADIUS_SM))
        .inner_margin(Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).font(semibold(TEXT_META)).color(tone));
        });
}

#[cfg(test)]
impl KilnApp {
    /// Read the repository and wait for it, for renders and tests.
    pub(crate) fn read_git_now(&mut self) {
        // The initial worker may still return a snapshot from before git init.
        self.git = self.git.restarted();
        let root = self.project.as_ref().unwrap().root().to_path_buf();
        let epoch = self.git.epoch;
        self.git.looked = Some(Instant::now());
        self.git.stale = false;
        let found = Box::new(look(&root));
        self.git_news(epoch, GitNews::Snapshot(found));
        if let Some((path, name)) = self
            .active_file
            .clone()
            .and_then(|path| Some((path.clone(), self.path_from_top(&path)?)))
        {
            let text = self.git.repository().unwrap().read(Version::Head, &name);
            self.git.base_asked = Some(path.clone());
            self.git_news(epoch, GitNews::Base(path, text.unwrap().map(plain)));
        }
    }

    pub(crate) fn compare_first(&mut self) {
        let entry = self.git.ready().unwrap().status.entries[0].clone();
        self.compare(&entry, false);
    }
}

#[cfg(test)]
impl SourceControl {
    pub(crate) fn all_staged(&self) -> bool {
        !self.working
            && self.ready().is_some_and(|snapshot| {
                let entries = &snapshot.status.entries;
                !entries.is_empty()
                    && entries
                        .iter()
                        .all(|entry| entry.staged.is_some() && entry.unstaged.is_none())
            })
    }

    pub(crate) fn write_message(&mut self, message: &str) {
        self.message = message.into();
    }
}
