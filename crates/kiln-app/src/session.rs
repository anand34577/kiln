//! Picking up where the last session ended: open files, the caret, breakpoints,
//! watches and text that was never saved. Kept next to the settings, outside
//! the project.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::app::KilnApp;

const EVERY: Duration = Duration::from_secs(3);
/// More unsaved text than this is not kept.
const MOST: usize = 8 * 1024 * 1024;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Session {
    root: PathBuf,
    open: Vec<PathBuf>,
    active: Option<PathBuf>,
    line: usize,
    column: usize,
    breakpoints: Vec<(PathBuf, usize)>,
    watches: Vec<String>,
    unsaved: Vec<Unsaved>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Unsaved {
    path: PathBuf,
    /// Of the file the text was based on. Empty when that file was gone.
    digest: String,
    text: String,
}

#[derive(Default)]
pub(crate) struct Sessions {
    checked: Option<Instant>,
    written: String,
    number: u64,
    /// The newest session on disk, so that a slow write cannot replace it.
    newest: Arc<Mutex<u64>>,
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn write(path: &Path, text: &str, number: u64, newest: &Mutex<u64>) {
    let mut newest = newest
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *newest > number {
        return;
    }
    *newest = number;
    let folder = path.parent().unwrap_or(Path::new("."));
    let result = std::fs::create_dir_all(folder)
        .and_then(|()| kiln_core::atomic_write(path, text.as_bytes()));
    if let Err(error) = result {
        tracing::warn!(%error, "could not keep the session");
    }
}

impl KilnApp {
    fn session_file(&self, root: &Path) -> PathBuf {
        let name = format!("{}.json", digest(root.to_string_lossy().as_bytes()));
        let folder = self.settings_store.path().with_file_name("sessions");
        folder.join(name)
    }

    fn session(&self, with_unsaved: bool) -> Option<Session> {
        let root = self.project.as_ref()?.root().to_path_buf();
        let (breakpoints, watches) = self.debug.kept();
        let open = self.open_paths();
        let mut unsaved = Vec::new();
        if with_unsaved {
            let editors = self.editors.lock().ok()?;
            let mut room = MOST;
            for path in open.iter().filter(|path| editors.is_dirty(path)) {
                let text = editors.text(path).unwrap_or_default();
                // A file that was deleted outside Kiln still has unsaved text,
                // and this copy is then the only one.
                let base = std::fs::read(root.join(path)).ok();
                if text.len() <= room {
                    room -= text.len();
                    unsaved.push(Unsaved {
                        path: path.clone(),
                        digest: base.map(|base| digest(&base)).unwrap_or_default(),
                        text,
                    });
                }
            }
        }
        Some(Session {
            root,
            open,
            active: self.active_file.clone(),
            line: self.cursor_line,
            column: self.cursor_column,
            breakpoints,
            watches,
            unsaved,
        })
    }

    /// Keep the session now and then, so a crash costs seconds at most.
    pub(crate) fn tick_session(&mut self, context: &egui::Context) {
        if self.project.is_none() || self.exiting {
            return;
        }
        if self.sessions.checked.is_some_and(|at| at.elapsed() < EVERY) {
            context.request_repaint_after(EVERY);
            return;
        }
        self.sessions.checked = Some(Instant::now());
        self.keep_session(true, false);
    }

    /// Write the session if it changed. Unsaved text is left out once the user
    /// decided to give it up.
    pub(crate) fn keep_session(&mut self, with_unsaved: bool, now: bool) {
        let Some(session) = self.session(with_unsaved) else {
            return;
        };
        let Ok(text) = serde_json::to_string(&session) else {
            return;
        };
        if text == self.sessions.written && !now {
            return;
        }
        self.sessions.written.clone_from(&text);
        self.sessions.number += 1;
        let number = self.sessions.number;
        let path = self.session_file(&session.root);
        let newest = self.sessions.newest.clone();
        if now {
            write(&path, &text, number, &newest);
        } else {
            self.handle
                .spawn_blocking(move || write(&path, &text, number, &newest));
        }
    }

    /// Open what was open the last time. Anything that is gone is left out.
    pub(crate) fn restore_session(&mut self) {
        let Some(project) = self.project.clone() else {
            return;
        };
        let file = self.session_file(project.root());
        let Some(session) = std::fs::read(&file)
            .ok()
            .and_then(|text| serde_json::from_slice::<Session>(&text).ok())
            .filter(|session| session.root == project.root())
        else {
            return;
        };
        let (mut recovered, mut kept) = (0, None);
        if let Ok(mut editors) = self.editors.lock() {
            for path in &session.open {
                let _ = editors.open(&project, path);
            }
            for unsaved in session.unsaved {
                if !project.root().join(&unsaved.path).exists() {
                    let back = editors.restore_missing(&project, &unsaved.path, &unsaved.text);
                    if let Err(error) = &back {
                        tracing::warn!(%error, "could not bring back a deleted file");
                    }
                    recovered += usize::from(back.is_ok());
                    continue;
                }
                if !editors.contains(&unsaved.path) {
                    continue;
                }
                let base = std::fs::read(project.root().join(&unsaved.path));
                if base.is_ok_and(|base| digest(&base) == unsaved.digest) {
                    let origin = kiln_project::EditOrigin::User;
                    let applied = editors.apply_text(&unsaved.path, unsaved.text, origin);
                    recovered += usize::from(applied.is_ok());
                    continue;
                }
                // The file went on without Kiln, so it must not be replaced.
                let folder = file.with_extension("recovered");
                let name = unsaved.path.file_name().unwrap_or_default();
                let place = folder.join(format!(
                    "{}-{}",
                    digest(unsaved.text.as_bytes()),
                    name.to_string_lossy()
                ));
                let saved = std::fs::create_dir_all(&folder)
                    .and_then(|()| kiln_core::atomic_write(&place, unsaved.text.as_bytes()));
                if saved.is_ok() {
                    kept = Some((unsaved.path, place));
                }
            }
        }
        let active = session.active.or_else(|| self.active_file.clone());
        if let Some(path) = active.filter(|path| self.open_paths().contains(path)) {
            if self.active_file.as_ref() == Some(&path) {
                self.sync_active_editor();
            } else if let Err(error) = self.select_file(path) {
                tracing::info!(%error, "could not reopen a file");
            }
            self.pending_jump = Some((session.line.max(1), session.column.max(1)));
        }
        self.debug.restore(session.breakpoints, session.watches);
        if recovered > 0 {
            let files = if recovered == 1 { "file" } else { "files" };
            self.status = format!("Brought back unsaved changes in {recovered} {files}");
        }
        if let Some((path, place)) = kept {
            self.error = Some(format!(
                "{} changed while Kiln was closed. Your unsaved version of it is in {}.",
                crate::views::slashed(&path),
                place.display()
            ));
        }
    }
}
