//! A folder with a plain English path, for compilers that need one.
//!
//! The AVR compiler for Windows cannot open files under folders named in
//! Hindi, Cyrillic and many other scripts. Work it has to open goes here when
//! the usual place has such a name.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Whether every compiler Kiln runs can open files under `path`.
pub fn is_plain(path: &Path) -> bool {
    !cfg!(windows) || path.to_string_lossy().is_ascii()
}

/// A private folder with a plain path, or nothing where none could be made.
pub fn folder() -> Option<&'static Path> {
    static FOLDER: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOLDER.get_or_init(find).as_deref()
}

/// `path` itself, or its own place under the plain folder.
pub fn place(path: &Path, group: &str) -> PathBuf {
    if is_plain(path) {
        return path.to_owned();
    }
    folder().map_or_else(|| path.to_owned(), |root| place_in(root, path, group))
}

fn place_in(root: &Path, path: &Path, group: &str) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    path.hash(&mut hasher);
    root.join(group).join(format!("{:016x}", hasher.finish()))
}

fn find() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let data = directories::ProjectDirs::from("studio", "kiln", "kiln")?
        .data_local_dir()
        .to_owned();
    if is_plain(&data) {
        let plain = data.join("work");
        std::fs::create_dir_all(&plain).ok()?;
        return Some(plain);
    }
    // The name is random and remembered in the user's own folder, so another
    // account cannot prepare the shared place in advance.
    let note = data.join("plain-folder.txt");
    let shared = PathBuf::from(std::env::var_os("ProgramData")?);
    if let Ok(known) = std::fs::read_to_string(&note) {
        let known = PathBuf::from(known.trim());
        if known.parent() == Some(shared.as_path()) && known.is_dir() && !known.is_symlink() {
            return Some(known);
        }
    }
    let new = shared.join(format!("kiln-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&new).ok()?;
    let remembered = std::fs::create_dir_all(&data)
        .and_then(|()| crate::atomic_write(&note, new.to_string_lossy().as_bytes()));
    if remembered.is_err() || !private(&new) {
        let _ = std::fs::remove_dir(&new);
        return None;
    }
    Some(new)
}

/// Leave only this user, administrators and the system with access.
fn private(folder: &Path) -> bool {
    let Ok(user) = std::env::var("USERNAME") else {
        return false;
    };
    let owner = match std::env::var("USERDOMAIN") {
        Ok(domain) => format!("{domain}\\{user}"),
        Err(_) => user,
    };
    let mut command = std::process::Command::new("icacls");
    command
        .arg(folder)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("{owner}:(OI)(CI)F"))
        .args(["*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command.status().is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths_stay_and_others_get_a_stable_place_of_their_own() {
        let plain = Path::new("C:/Sketches/Blink");
        assert_eq!(place(plain, "projects"), plain);
        let root = Path::new("C:/ProgramData/kiln");
        let hindi = place_in(root, Path::new("C:/प्रोजेक्ट/Blink"), "projects");
        assert!(hindi.starts_with(root) && hindi.to_string_lossy().is_ascii());
        assert_eq!(
            hindi,
            place_in(root, Path::new("C:/प्रोजेक्ट/Blink"), "projects")
        );
        assert_ne!(
            hindi,
            place_in(root, Path::new("C:/Проект/Blink"), "projects")
        );
    }
}
