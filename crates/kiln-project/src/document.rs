use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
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
    /// Kept beside the text, because it is asked for on every frame.
    dirty: bool,
    /// The file was not UTF-8 when it was read. Saving makes it UTF-8.
    legacy: bool,
    undo: Vec<String>,
    redo: Vec<String>,
    last_origin: Option<EditOrigin>,
    /// The last edit typed a single word character, so the next one joins it.
    typing: bool,
}

impl Document {
    pub fn open(path: PathBuf) -> Result<Self> {
        let (text, legacy) = read_text(&path)?;
        let mut document = Self::from_text(path, text);
        document.from_disk = true;
        document.legacy = legacy;
        Ok(document)
    }

    pub fn from_text(path: PathBuf, text: String) -> Self {
        Self {
            path,
            rope: Rope::from_str(&text),
            saved_text: text,
            from_disk: false,
            dirty: false,
            legacy: false,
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
        self.dirty
    }

    /// Whether the file was in an older encoding than UTF-8.
    pub fn is_legacy(&self) -> bool {
        self.legacy
    }

    fn mark(&mut self) {
        self.dirty = self.rope != self.saved_text.as_str();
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
        self.mark();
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
            self.mark();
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
        self.mark();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.text());
        self.rope = Rope::from_str(&next);
        self.typing = false;
        self.mark();
        true
    }

    /// Take over what another program wrote, as a step that can be undone.
    /// Unsaved edits are never replaced.
    pub fn reload_if_changed(&mut self) -> bool {
        if !self.from_disk || self.is_dirty() {
            return false;
        }
        match read_text(&self.path) {
            Ok((text, legacy)) if text != self.saved_text => {
                self.replace_text(text.clone(), EditOrigin::External);
                self.saved_text = text;
                self.legacy = legacy;
                self.mark();
                true
            }
            _ => false,
        }
    }

    /// Whether another program wrote something here that saving would replace.
    /// A file that is gone is no conflict: saving brings it back.
    pub fn conflicts(&self) -> Result<bool> {
        let bytes = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(self.failed("read", &error)),
        };
        let disk = kiln_core::text::decode(&bytes);
        Ok(if self.from_disk {
            disk != self.saved_text
        } else {
            self.rope != disk.as_str()
        })
    }

    fn failed(&self, action: &'static str, error: &std::io::Error) -> ProjectError {
        ProjectError::File {
            action,
            file: self.name(),
            reason: kiln_core::text::plain_io(error),
        }
    }

    fn name(&self) -> String {
        let name = self.path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    /// Replace the unsaved edits with what is on disk. Undo brings them back.
    pub fn take_disk(&mut self) -> Result<()> {
        let (text, legacy) = read_text(&self.path)?;
        self.replace_text(text.clone(), EditOrigin::External);
        self.saved_text = text;
        self.from_disk = true;
        self.legacy = legacy;
        self.mark();
        Ok(())
    }

    pub fn save(&mut self) -> Result<()> {
        if self.conflicts()? {
            if !self.dirty {
                // Nothing here to lose, so the newer version is simply shown.
                return self.take_disk();
            }
            return Err(ProjectError::ChangedOnDisk(self.name()));
        }
        self.overwrite()
    }

    /// Save even over what another program wrote.
    pub fn overwrite(&mut self) -> Result<()> {
        let text = self.text();
        self.path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| kiln_core::write_project_file(&self.path, text.as_bytes()))
            .map_err(|error| self.failed("save", &error))?;
        self.from_disk = true;
        self.saved_text = text;
        self.legacy = false;
        self.mark();
        Ok(())
    }
}

/// Read a text file, and say whether it was in an older encoding than UTF-8.
/// Files with zero bytes are not text.
pub fn read_text(path: &Path) -> Result<(String, bool)> {
    let bytes = fs::read(path)?;
    if bytes.contains(&0) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        return Err(ProjectError::NotText(name.into_owned()));
    }
    Ok(match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(error) => (kiln_core::text::decode(error.as_bytes()), true),
    })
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

    /// Bring back text that was never saved and whose file is gone. It stays
    /// unsaved, so nothing appears in the project until the user saves it.
    pub fn restore_missing(
        &mut self,
        project: &Project,
        relative: &Path,
        text: &str,
    ) -> Result<()> {
        if project.guard(relative) == crate::Guard::Protected {
            return Err(ProjectError::Protected(relative.display().to_string()));
        }
        let path = project.resolve(relative)?;
        let mut document = Document::from_text(path, String::new());
        document.replace_text(text.to_owned(), EditOrigin::User);
        document.undo.clear();
        self.documents
            .entry(relative.to_path_buf())
            .or_insert(document);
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

    pub fn is_legacy(&self, relative: impl AsRef<Path>) -> bool {
        self.documents
            .get(relative.as_ref())
            .is_some_and(Document::is_legacy)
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

    /// Take text from the editor, which works in `\n` line endings.
    pub fn apply_editor_text(
        &mut self,
        relative: impl AsRef<Path>,
        text: String,
        origin: EditOrigin,
    ) -> Result<bool> {
        let document = self.document_mut(relative.as_ref())?;
        let text = crate::endings::restore(&document.text(), text);
        Ok(document.replace_text(text, origin))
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

    pub fn overwrite(&mut self, relative: impl AsRef<Path>) -> Result<()> {
        self.document_mut(relative.as_ref())?.overwrite()
    }

    pub fn take_disk(&mut self, relative: impl AsRef<Path>) -> Result<()> {
        self.document_mut(relative.as_ref())?.take_disk()
    }

    /// The first file with unsaved edits that another program changed too.
    pub fn conflict(&self) -> Option<PathBuf> {
        self.documents
            .iter()
            .find(|(_, document)| document.is_dirty() && document.conflicts().unwrap_or(false))
            .map(|(path, _)| path.clone())
    }

    pub fn has_changes(&self) -> bool {
        self.documents.values().any(Document::is_dirty)
    }

    /// Save every file that can be saved, then say which could not.
    pub fn save_all(&mut self) -> Result<()> {
        let mut failed = Vec::new();
        for document in self.documents.values_mut() {
            if document.is_dirty() {
                failed.extend(document.save().err());
            }
        }
        if failed.len() > 1 {
            let reasons: Vec<_> = failed.iter().map(ToString::to_string).collect();
            return Err(ProjectError::InvalidEdit(format!(
                "{} files were not saved. {}",
                failed.len(),
                reasons.join(" ")
            )));
        }
        failed.pop().map_or(Ok(()), Err)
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
    fn a_file_deleted_outside_is_saved_again() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sub/a.h");
        fs::create_dir(directory.path().join("sub")).unwrap();
        fs::write(&path, "one").unwrap();
        let mut document = Document::open(path.clone()).unwrap();
        document.replace_text("mine".into(), EditOrigin::User);
        fs::remove_dir_all(directory.path().join("sub")).unwrap();
        document.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert!(!document.is_dirty());
    }

    #[test]
    fn a_conflict_is_settled_either_way() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.h");
        fs::write(&path, "one").unwrap();
        let mut document = Document::open(path.clone()).unwrap();
        document.replace_text("mine".into(), EditOrigin::User);
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(
            document.save(),
            Err(ProjectError::ChangedOnDisk(name)) if name == "a.h"
        ));
        document.take_disk().unwrap();
        assert_eq!(
            (document.text().as_str(), document.is_dirty()),
            ("theirs", false)
        );
        assert!(document.undo() && document.is_dirty());
        fs::write(&path, "again").unwrap();
        document.overwrite().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    }

    #[test]
    fn one_failure_does_not_keep_other_files_from_being_saved() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        let mut editors = EditorService::default();
        for name in ["a.h", "b.h", "c.h"] {
            project.create_file(name, "old").unwrap();
            editors.open(&project, name).unwrap();
            let edited = editors.apply_text(name, "new".into(), EditOrigin::User);
            assert!(edited.unwrap());
        }
        project.write_file("a.h", "theirs").unwrap();
        let error = editors.save_all().unwrap_err().to_string();
        assert!(error.starts_with("a.h was changed"), "{error}");
        assert_eq!(editors.conflict(), Some("a.h".into()));
        assert_eq!(project.read_file("b.h").unwrap(), "new");
        assert_eq!(project.read_file("c.h").unwrap(), "new");
    }

    #[test]
    fn an_older_encoding_opens_and_is_saved_as_utf8() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("old.h");
        fs::write(&path, b"// 25\xb0C\n").unwrap();
        let mut document = Document::open(path.clone()).unwrap();
        assert!(document.is_legacy() && !document.is_dirty());
        assert_eq!(document.text(), "// 25°C\n");
        document.replace_text("// 26°C\n".into(), EditOrigin::User);
        document.save().unwrap();
        assert!(!document.is_legacy());
        assert_eq!(fs::read(&path).unwrap(), "// 26°C\n".as_bytes());
        fs::write(&path, b"\x7fELF\0\0").unwrap();
        assert!(matches!(
            Document::open(path),
            Err(ProjectError::NotText(_))
        ));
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
