use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{ProjectError, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    Arduino,
    PlatformIo,
    #[serde(rename = "micropython")]
    MicroPython,
}

/// A canonical project root. All file APIs accept paths relative to this root.
#[derive(Clone, Debug)]
pub struct Project {
    root: PathBuf,
    kind: ProjectKind,
}

impl Project {
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = dunce::canonicalize(root.as_ref())?;
        if !root.is_dir() {
            return Err(ProjectError::InvalidProject(format!(
                "{} is not a directory",
                root.display()
            )));
        }
        let kind = detect_kind(&root)?;
        Ok(Self { root, kind })
    }

    pub fn create_arduino(parent: impl AsRef<Path>, name: &str) -> Result<Self> {
        validate_sketch_name(name)?;
        let root = parent.as_ref().join(name);
        fs::create_dir_all(parent.as_ref())?;
        fs::create_dir(&root)?;
        let main = root.join(format!("{name}.ino"));
        if !main.exists() {
            fs::write(
                main,
                "void setup() {\n  // put your setup code here, to run once:\n\n}\n\nvoid loop() {\n  // put your main code here, to run repeatedly:\n\n}\n",
            )?;
        }
        Self::open(root)
    }

    /// Copy a sketch, such as a library's example, into `parent` and open the
    /// copy. A taken name gets a number; nothing is ever replaced.
    pub fn copy_sketch(from: &Path, parent: &Path) -> Result<Self> {
        const MOST_FILES: usize = 500;
        const MOST_BYTES: u64 = 50 * 1024 * 1024;
        fn copy(from: &Path, to: &Path, files: &mut usize, bytes: &mut u64) -> Result<()> {
            fs::create_dir(to)?;
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                let target = to.join(entry.file_name());
                if kind.is_dir() {
                    copy(&entry.path(), &target, files, bytes)?;
                } else if kind.is_file() {
                    *files += 1;
                    *bytes += entry.metadata()?.len();
                    if *files > MOST_FILES || *bytes > MOST_BYTES {
                        return Err(ProjectError::InvalidProject(
                            "the sketch is too large to copy".into(),
                        ));
                    }
                    // Without the read-only mark that package files may have.
                    fs::write(target, fs::read(entry.path())?)?;
                }
            }
            Ok(())
        }
        let name = from
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        validate_sketch_name(&name)?;
        fs::create_dir_all(parent)?;
        let mut new = name.clone();
        let mut number = 2;
        while parent.join(&new).exists() {
            new = format!("{name}_{number}");
            number += 1;
        }
        let root = parent.join(&new);
        copy(from, &root, &mut 0, &mut 0)?;
        // A sketch has to be called like its folder.
        for extension in ["ino", "pde"] {
            let main = root.join(format!("{name}.{extension}"));
            if new != name && main.is_file() {
                fs::rename(main, root.join(format!("{new}.{extension}")))?;
            }
        }
        Self::open(root)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn kind(&self) -> ProjectKind {
        self.kind
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "sketch".to_string())
    }

    pub fn main_file(&self) -> Result<PathBuf> {
        match self.kind {
            ProjectKind::Arduino => {
                let expected = PathBuf::from(format!("{}.ino", self.name()));
                if self.root.join(&expected).is_file() {
                    return Ok(expected);
                }
                self.files()?
                    .into_iter()
                    .find(|path| path.extension().is_some_and(|ext| ext == "ino"))
                    .ok_or_else(|| ProjectError::InvalidProject("no .ino file found".into()))
            }
            ProjectKind::MicroPython => Ok("main.py".into()),
            ProjectKind::PlatformIo => Ok(PathBuf::from("platformio.ini")),
        }
    }

    /// Resolve a relative path and reject lexical or symlink escapes.
    pub fn resolve(&self, relative: impl AsRef<Path>) -> Result<PathBuf> {
        let relative = relative.as_ref();
        if relative.as_os_str().is_empty() {
            return Ok(self.root.clone());
        }
        if relative.is_absolute()
            || relative.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(ProjectError::PathEscape(relative.display().to_string()));
        }
        let candidate = self.root.join(relative);
        if candidate.exists() {
            let canonical = dunce::canonicalize(&candidate)?;
            if !canonical.starts_with(&self.root) {
                return Err(ProjectError::PathEscape(relative.display().to_string()));
            }
            return Ok(canonical);
        }
        let parent = candidate
            .parent()
            .ok_or_else(|| ProjectError::PathEscape(relative.display().to_string()))?;
        let canonical_parent = dunce::canonicalize(parent).map_err(|_| {
            ProjectError::InvalidProject(format!(
                "parent directory does not exist: {}",
                parent.display()
            ))
        })?;
        if !canonical_parent.starts_with(&self.root) {
            return Err(ProjectError::PathEscape(relative.display().to_string()));
        }
        let file_name = candidate
            .file_name()
            .ok_or_else(|| ProjectError::PathEscape(relative.display().to_string()))?;
        Ok(canonical_parent.join(file_name))
    }

    pub fn read_file(&self, relative: impl AsRef<Path>) -> Result<String> {
        let path = self.resolve(relative)?;
        Ok(fs::read_to_string(path)?)
    }

    pub fn create_file(&self, relative: impl AsRef<Path>, contents: &str) -> Result<()> {
        use std::io::Write;
        let path = self.resolve_for_write(relative.as_ref())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::File::create_new(path)?.write_all(contents.as_bytes())?;
        Ok(())
    }

    pub fn write_file(&self, relative: impl AsRef<Path>, contents: &str) -> Result<PathBuf> {
        let relative = relative.as_ref();
        let path = self.resolve_for_write(relative)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        kiln_core::atomic_write(&path, contents.as_bytes())?;
        Ok(path)
    }

    /// Rename or move a file inside the project. Never replaces another file.
    pub fn rename_file(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
        let source = self.resolve(from)?;
        if !source.is_file() {
            return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
        }
        let target = self.resolve_for_write(to.as_ref())?;
        // Changing only the case of a name finds the file itself on Windows.
        let target = match to.as_ref().file_name() {
            Some(name) if target == source => target.with_file_name(name),
            _ if target.exists() => {
                return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
            }
            _ => target,
        };
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(source, target)?;
        Ok(())
    }

    /// Delete one file for good. Folders are refused.
    pub fn delete_file(&self, relative: impl AsRef<Path>) -> Result<()> {
        Ok(fs::remove_file(self.resolve(relative)?)?)
    }

    pub fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        collect_files(&self.root, &self.root, &mut files)?;
        files.sort();
        Ok(files)
    }

    fn resolve_for_write(&self, relative: &Path) -> Result<PathBuf> {
        // Create parents one level at a time so resolve() can validate each existing ancestor.
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(ProjectError::PathEscape(relative.display().to_string()));
            };
            current.push(part);
            if current.is_symlink() || current.try_exists()? {
                let canonical = dunce::canonicalize(&current)?;
                if !canonical.starts_with(&self.root) {
                    return Err(ProjectError::PathEscape(relative.display().to_string()));
                }
                current = canonical;
            }
        }
        Ok(current)
    }
}

fn detect_kind(root: &Path) -> Result<ProjectKind> {
    if root.join("platformio.ini").is_file() {
        return Ok(ProjectKind::PlatformIo);
    }
    let has_sketch = fs::read_dir(root)?
        .filter_map(std::result::Result::ok)
        .any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "ino")
        });
    if has_sketch {
        return Ok(ProjectKind::Arduino);
    }
    if root.join("main.py").is_file() {
        return Ok(ProjectKind::MicroPython);
    }
    Err(ProjectError::InvalidProject(format!(
        "{} needs platformio.ini, an .ino file or main.py",
        root.display()
    )))
}

fn validate_sketch_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        });
    if valid {
        Ok(())
    } else {
        Err(ProjectError::InvalidProject(
            "sketch names may contain only ASCII letters, numbers, '_' and '-'".into(),
        ))
    }
}

fn collect_files(root: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(
                name.as_ref(),
                ".git" | ".kiln" | "target" | "build" | ".pio"
            ) {
                continue;
            }
            collect_files(root, &path, files)?;
        } else if file_type.is_file() {
            if let Ok(relative) = path.strip_prefix(root) {
                files.push(relative.to_path_buf());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renaming_never_replaces_or_leaves_the_project() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        project.create_file("motor.h", "motor").unwrap();
        project.create_file("other.h", "other").unwrap();
        assert!(project.rename_file("motor.h", "other.h").is_err());
        assert!(project.rename_file("motor.h", "../motor.h").is_err());
        assert!(project.rename_file("missing.h", "new.h").is_err());
        assert_eq!(project.read_file("other.h").unwrap(), "other");

        project.rename_file("motor.h", "Motor.h").unwrap();
        let named = |name: &str| {
            let entries = fs::read_dir(project.root()).unwrap();
            entries.flatten().any(|entry| entry.file_name() == name)
        };
        assert!(named("Motor.h") && !named("motor.h"));
        project.rename_file("Motor.h", "src/drive/motor.h").unwrap();
        assert_eq!(project.read_file("src/drive/motor.h").unwrap(), "motor");

        assert!(project.delete_file("src").is_err());
        assert!(project.delete_file("../x").is_err());
        project.delete_file("other.h").unwrap();
        assert!(!project.root().join("other.h").exists());
    }

    #[test]
    fn creates_an_arduino_sketch_with_the_standard_main_file() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        assert_eq!(project.kind(), ProjectKind::Arduino);
        assert_eq!(project.main_file().unwrap(), PathBuf::from("Blink.ino"));
        assert!(project.root().join("Blink.ino").is_file());
    }

    #[test]
    fn rejects_parent_and_absolute_paths() {
        let directory = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(directory.path(), "Blink").unwrap();
        assert!(project.resolve("../secret").is_err());
        assert!(project.resolve("/tmp/secret").is_err());
    }

    #[test]
    fn detects_platformio_projects() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(
            directory.path().join("platformio.ini"),
            "[env:uno]\nplatform = atmelavr\n",
        )
        .unwrap();
        assert_eq!(
            Project::open(directory.path()).unwrap().kind(),
            ProjectKind::PlatformIo
        );
    }

    #[test]
    fn nested_create_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::create_arduino(dir.path(), "Blink").unwrap();
        assert!(Project::create_arduino(dir.path(), "Blink").is_err());
        project.create_file("src/libs/a.h", "keep").unwrap();
        assert!(project.create_file("src/libs/a.h", "").is_err());
        assert!(project.create_file("../oops", "").is_err());
        assert_eq!(project.read_file("src/libs/a.h").unwrap(), "keep");
    }
}
