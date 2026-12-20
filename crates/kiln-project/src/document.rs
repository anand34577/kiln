use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use ropey::Rope;
use serde::{Deserialize, Serialize};

use crate::{Project, ProjectError, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOrigin {
    User,
    Agent,
    Mcp,
    Formatter,
    /// Another program wrote the file.
    External,
}

#[derive(Clone, Debug)]
pub struct TextEdit {
    pub start_byte: usize,
    pub end_byte: usize,
    pub replacement: String,
}

#[derive(Clone, Debug)]
pub struct Document {
    path: PathBuf,
    rope: Rope,
    saved_text: String,
    from_disk: bool,
    undo: Vec<String>,
    redo: Vec<String>,
    last_origin: Option<EditOrigin>,
    /// The last edit typed a single word character, so the next one joins it.
    typing: bool,
}

impl Document {
    pub fn open(path: PathBuf) -> Result<Self> {
        let text = fs::read_to_string(&path)?;
        let mut document = Self::from_text(path, text);
        document.from_disk = true;
        Ok(document)
    }

    pub fn from_text(path: PathBuf, text: String) -> Self {
        Self {
            path,
            rope: Rope::from_str(&text),
            saved_text: text,
            from_disk: false,
            undo: Vec::new(),
            redo: Vec::new(),
            last_origin: None,
            typing: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    pub fn is_dirty(&self) -> bool {
        self.rope != self.saved_text.as_str()
    }

    pub fn last_origin(&self) -> Option<EditOrigin> {
        self.last_origin
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn replace_rope(&mut self, rope: Rope, origin: EditOrigin) {
        if self.undo.len() >= 256 {
            self.undo.remove(0);
        }
        let previous = self.text();
        self.undo.push(previous);
        self.redo.clear();
        self.rope = rope;
        self.last_origin = Some(origin);
        self.typing = false;
    }

    pub fn replace_text(&mut self, text: String, origin: EditOrigin) -> bool {
        let current = self.text();
        if text == current {
            return false;
        }
        // Undo removes a typed word at a time rather than a letter.
        let typed = origin == EditOrigin::User && typed_word_character(&current, &text);
        if typed && self.typing && !self.undo.is_empty() {
            self.rope = Rope::from_str(&text);
            self.redo.clear();
            return true;
        }
        self.replace_rope(Rope::from_str(&text), origin);
        self.typing = typed;
        true
    }

    pub fn apply_edit(&mut self, edit: &TextEdit, origin: EditOrigin) -> Result<bool> {
        let current = self.text();
        if edit.start_byte > edit.end_byte
            || edit.end_byte > current.len()
            || !current.is_char_boundary(edit.start_byte)
            || !current.is_char_boundary(edit.end_byte)
        {
            return Err(ProjectError::InvalidEdit(format!(
                "byte range {}..{} is invalid for a {} byte document",
                edit.start_byte,
                edit.end_byte,
                current.len()
            )));
        }
        if current[edit.start_byte..edit.end_byte] == edit.replacement {
            return Ok(false);
        }
        let start = self.rope.byte_to_char(edit.start_byte);
        let end = self.rope.byte_to_char(edit.end_byte);
        let mut rope = self.rope.clone();
        rope.remove(start..end);
        rope.insert(start, &edit.replacement);
        self.replace_rope(rope, origin);
        Ok(true)
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.text());
        self.rope = Rope::from_str(&previous);
        self.typing = false;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.text());
        self.rope = Rope::from_str(&next);
        self.typing = false;
        true
    }

    /// Take over what another program wrote, as a step that can be undone.
    /// Unsaved edits are never replaced.
    pub fn reload_if_changed(&mut self) -> bool {
        if !self.from_disk || self.is_dirty() {
            return false;
        }
        match fs::read_to_string(&self.path) {
            Ok(text) if text != self.saved_text => {
                self.replace_text(text.clone(), EditOrigin::External);
                self.saved_text = text;
                true
            }
            _ => false,
        }
    }

    pub fn save(&mut self) -> Result<()> {
        let text = self.text();
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        if self.from_disk && fs::read_to_string(&self.path)? != self.saved_text {
            return Err(ProjectError::InvalidEdit(format!(
                "{} changed on disk. Copy your edits before reopening the file.",
                self.path.display()
            )));
        }
        kiln_core::atomic_write(&self.path, text.as_bytes())?;
        self.from_disk = true;
        self.saved_text = text;
        Ok(())
    }
}

/// Whether `after` is `before` with one letter, digit or underscore added.
fn typed_word_character(before: &str, after: &str) -> bool {
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum();
    let mut rest = after[prefix..].chars();
    rest.next()
        .is_some_and(|character| character.is_alphanumeric() || character == '_')
        && rest.as_str() == &before[prefix..]
}

/// All user, agent, formatter and MCP edits pass through this service.
#[derive(Default, Debug)]
pub struct EditorService {
    documents: BTreeMap<PathBuf, Document>,
}

impl EditorService {
    pub fn open(&mut self, project: &Project, relative: impl AsRef<Path>) -> Result<()> {
        let relative = relative.as_ref().to_path_buf();
        if self.documents.contains_key(&relative) {
            return Ok(());
        }
        let path = project.resolve(&relative)?;
        let document = Document::open(path)?;
        self.documents.insert(relative, document);
        Ok(())
    }

    pub fn close(&mut self, relative: impl AsRef<Path>) {
        self.documents.remove(relative.as_ref());
    }

    pub fn contains(&self, relative: impl AsRef<Path>) -> bool {
        self.documents.contains_key(relative.as_ref())
    }

    pub fn text(&self, relative: impl AsRef<Path>) -> Option<String> {
        self.documents.get(relative.as_ref()).map(Document::text)
    }

    pub fn is_dirty(&self, relative: impl AsRef<Path>) -> bool {
        self.documents
            .get(relative.as_ref())
            .is_some_and(Document::is_dirty)
    }

    pub fn last_origin(&self, relative: impl AsRef<Path>) -> Option<EditOrigin> {
        self.documents
            .get(relative.as_ref())
            .and_then(Document::last_origin)
    }

    pub fn apply_text(
        &mut self,
        relative: impl AsRef<Path>,
        text: String,
        origin: EditOrigin,
    ) -> Result<bool> {
        Ok(self
            .document_mut(relative.as_ref())?
            .replace_text(text, origin))
    }

    pub fn apply_edit(
        &mut self,
        relative: impl AsRef<Path>,
        edit: &TextEdit,
        origin: EditOrigin,
    ) -> Result<bool> {
        self.document_mut(relative.as_ref())?
            .apply_edit(edit, origin)
    }

    pub fn undo(&mut self, relative: impl AsRef<Path>) -> Result<bool> {
        Ok(self.document_mut(relative.as_ref())?.undo())
    }

    pub fn redo(&mut self, relative: impl AsRef<Path>) -> Result<bool> {
        Ok(self.document_mut(relative.as_ref())?.redo())
    }

    pub fn save(&mut self, relative: impl AsRef<Path>) -> Result<()> {
        self.document_mut(relative.as_ref())?.save()
    }

    pub fn has_changes(&self) -> bool {
        self.documents.values().any(Document::is_dirty)
    }

    pub fn save_all(&mut self) -> Result<()> {
        for document in self.documents.values_mut() {
            if document.is_dirty() {
                document.save()?;
            }
        }
        Ok(())
    }

    /// Reload open files that another program changed, and say which.
    pub fn reload_changed(&mut self) -> Vec<PathBuf> {
        self.documents
            .iter_mut()
            .filter_map(|(path, document)| document.reload_if_changed().then(|| path.clone()))
            .collect()
    }

    pub fn open_paths(&self) -> Vec<PathBuf> {
        self.documents.keys().cloned().collect()
    }

    fn document_mut(&mut self, relative: &Path) -> Result<&mut Document> {
        self.documents
            .get_mut(relative)
            .ok_or_else(|| ProjectError::DocumentNotOpen(relative.display().to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_changes_are_taken_over_but_never_over_unsaved_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.h");
        fs::write(&path, "one").unwrap();
        let mut document = Document::open(path.clone()).unwrap();
        assert!(!document.reload_if_changed());
        fs::write(&path, "two").unwrap();
        assert!(document.reload_if_changed());
        assert_eq!(
            (document.text().as_str(), document.is_dirty()),
            ("two", false)
        );
        document.replace_text("mine".into(), EditOrigin::User);
        fs::write(&path, "three").unwrap();
        assert!(!document.reload_if_changed());
        assert_eq!(document.text(), "mine");
        assert!(document.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "three");
    }

    #[test]
    fn undo_removes_a_typed_word_at_a_time() {
        let mut document = Document::from_text("a.h".into(), String::new());
        for text in ["i", "in", "int", "int ", "int x"] {
            document.replace_text(text.into(), EditOrigin::User);
        }
        assert!(document.undo());
        assert_eq!(document.text(), "int ");
        assert!(document.undo());
        assert_eq!(document.text(), "int");
        assert!(document.undo());
        assert_eq!(document.text(), "");
        assert!(document.redo());
        assert_eq!(document.text(), "int");
    }

    #[test]
    fn edits_are_utf8_safe_and_undoable() {
        let mut document = Document::from_text("test.ino".into(), "a🦀b".into());
        let start = "a".len();
        let end = start + "🦀".len();
        document
            .apply_edit(
                &TextEdit {
                    start_byte: start,
                    end_byte: end,
                    replacement: "rust".into(),
                },
                EditOrigin::User,
            )
            .unwrap();
        assert_eq!(document.text(), "arustb");
        assert!(document.undo());
        assert_eq!(document.text(), "a🦀b");
        assert!(document.redo());
        assert_eq!(document.text(), "arustb");
    }

    #[test]
    fn invalid_byte_ranges_are_rejected() {
        let mut document = Document::from_text("test.ino".into(), "🦀".into());
        assert!(document
            .apply_edit(
                &TextEdit {
                    start_byte: 1,
                    end_byte: 2,
                    replacement: "x".into(),
                },
                EditOrigin::User,
            )
            .is_err());
    }

    #[test]
    fn save_replaces_the_document_without_leaving_a_temporary_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Blink.ino");
        let mut document = Document::from_text(path.clone(), "old".into());
        document.replace_text("new 🦀".into(), EditOrigin::User);
        document.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new 🦀");
        assert!(!directory.path().join("Blink.ino.kiln-tmp").exists());
        assert!(!document.is_dirty());
    }

    #[test]
    fn build_save_preserves_external_changes_and_blocks_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(dir.path(), "Blink").unwrap();
        let mut editors = EditorService::default();
        let file = "Blink.ino";
        editors.open(&project, file).unwrap();
        project.write_file(file, "external").unwrap();
        editors.save_all().unwrap();
        assert_eq!(project.read_file(file).unwrap(), "external");
        editors
            .apply_text(file, "local".into(), EditOrigin::User)
            .unwrap();
        assert!(editors.save_all().is_err());
        assert!(editors.has_changes());
        assert_eq!(project.read_file(file).unwrap(), "external");
    }
}
