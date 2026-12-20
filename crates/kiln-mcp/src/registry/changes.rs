//! Every file an assistant changed, or would like to change, with what was
//! there before. Nothing is lost until the user has looked at it.

use std::path::{Path, PathBuf};

use kiln_project::{diff::hunks, EditOrigin};

use super::ToolRegistry;
use crate::ToolError;

/// One file with its text on both sides. `None` means there is no file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Already in the project, or only a proposal that waits for the user.
    pub applied: bool,
}

/// What to do with a change, or with one hunk of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// Keep an applied change, or write a proposed one.
    Accept,
    /// Put back what was there, or drop a proposal.
    Reject,
}

impl ToolRegistry {
    /// The same workspace for an assistant that may only suggest: its edits
    /// are kept for review and never reach a file.
    pub fn proposing(&self) -> Self {
        Self {
            proposing: true,
            ..self.clone()
        }
    }

    /// Changes that wait for review. An applied change is compared with the
    /// file as it is now, so edits made since are part of it.
    pub fn changes(&self) -> Vec<Change> {
        let Ok(changes) = self.changes.lock() else {
            return Vec::new();
        };
        let mut changes = changes.clone();
        for change in changes.iter_mut().filter(|change| change.applied) {
            change.after = self.text_now(&change.path);
        }
        changes.retain(|change| change.before != change.after);
        changes
    }

    /// The text an assistant in this registry sees: its own proposal first.
    pub(super) fn proposed_text(&self, path: &Path) -> Option<String> {
        if !self.proposing {
            return None;
        }
        let changes = self.changes.lock().ok()?;
        let change = changes
            .iter()
            .find(|change| !change.applied && change.path == path)?;
        change.after.clone()
    }

    pub(super) fn text_now(&self, path: &Path) -> Option<String> {
        let open = self.lock_editors().ok()?.text(path);
        open.or_else(|| self.project().read_file(path).ok())
    }

    /// Remember a change. Edits to the same file join up.
    pub(super) fn record(&self, path: &Path, before: Option<String>, after: Option<String>) {
        let applied = !self.proposing;
        let Ok(mut changes) = self.changes.lock() else {
            return;
        };
        // A proposal for a file that has changed since no longer fits.
        changes.retain(|change| change.path != path || change.applied || !applied);
        let same = |change: &&mut Change| change.path == path && change.applied == applied;
        match changes.iter_mut().find(same) {
            Some(change) => change.after = after,
            None => changes.push(Change {
                path: path.to_path_buf(),
                before,
                after,
                applied,
            }),
        }
        changes.retain(|change| change.before != change.after);
    }

    /// Settle one change, or only its hunk number `hunk`. `seen` is what the
    /// user was looking at, so nothing else is ever written or removed.
    pub fn settle(
        &self,
        seen: &Change,
        hunk: Option<usize>,
        verdict: Verdict,
    ) -> Result<(), ToolError> {
        let stale = || {
            ToolError::InvalidArguments(format!(
                "{} has changed since. Look at it again first.",
                super::path_string(&seen.path)
            ))
        };
        let now = self.text_now(&seen.path);
        let expected = if seen.applied {
            &seen.after
        } else {
            &seen.before
        };
        let dropping = !seen.applied && verdict == Verdict::Reject;
        if !dropping && now != *expected {
            return Err(stale());
        }
        let (mut before, mut after) = (seen.before.clone(), seen.after.clone());
        match hunk {
            None if verdict == Verdict::Accept => before = after.clone(),
            None => after = before.clone(),
            Some(index) => {
                let old = before.clone().unwrap_or_default();
                let new = after.clone().unwrap_or_default();
                let found = hunks(&old, &new);
                let hunk = found.get(index).ok_or_else(stale)?;
                // The only hunk is the whole change, files that come or go too.
                match verdict {
                    Verdict::Accept if found.len() == 1 => before = after.clone(),
                    Verdict::Reject if found.len() == 1 => after = before.clone(),
                    Verdict::Accept => before = Some(hunk.taken(&old, &new)),
                    Verdict::Reject => after = Some(hunk.undone(&old, &new)),
                }
            }
        }
        match (seen.applied, verdict) {
            (true, Verdict::Reject) => self.put(&seen.path, now, after.clone())?,
            (false, Verdict::Accept) => self.put(&seen.path, now, before.clone())?,
            _ => {}
        }
        let mut changes = self
            .changes
            .lock()
            .map_err(|_| ToolError::Internal("the change list is unavailable".into()))?;
        let same = |change: &Change| change.path == seen.path && change.applied == seen.applied;
        if before == after {
            changes.retain(|change| !same(change));
        } else if let Some(change) = changes.iter_mut().find(|change| same(change)) {
            change.before = before;
            change.after = after;
        }
        Ok(())
    }

    /// Make a file hold `to`, or make it go away.
    fn put(&self, path: &Path, from: Option<String>, to: Option<String>) -> Result<(), ToolError> {
        match to {
            Some(text) if from.is_none() => Ok(self.project().create_file(path, &text)?),
            Some(text) => {
                let mut editors = self.lock_editors()?;
                if editors.contains(path) {
                    editors.apply_text(path, text, EditOrigin::Agent)?;
                    editors.save(path)?;
                } else {
                    self.project().write_file(path, &text)?;
                }
                Ok(())
            }
            None => {
                self.lock_editors()?.close(path);
                Ok(self.project().delete_file(path)?)
            }
        }
    }
}
