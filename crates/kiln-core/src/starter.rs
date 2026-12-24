//! The packaged Arduino toolchain uses a private, writable data directory.
//! Source builds keep using the system CLI. Only the packaged CLI gets these paths.
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        OnceLock,
    },
    thread,
};

use parking_lot::Mutex;

/// Kinds of thing the kit brings with it. The manifest is written last, so a
/// copy that stops halfway is never mistaken for a finished one.
const PARTS: [&str; 2] = ["data", "user"];

static ACTIVE: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
static SETUP: Mutex<Setup> = Mutex::new(Setup::Pending);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// How far the private copy of the bundled toolchain has got.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Setup {
    /// Nothing has been looked at yet.
    Pending,
    /// No kit ships beside the executable, so the system tools are used.
    Absent,
    /// Copying the kit; `done` of `total` bytes so far.
    Preparing { done: u64, total: u64 },
    /// The bundled toolchain is in use.
    Ready,
    /// The copy stopped; `retry` starts it again, and `repair` starts over.
    Failed(String),
}

impl Setup {
    /// The part of the copy that is finished, 0 to 1, for a progress bar.
    pub fn fraction(&self) -> f32 {
        match self {
            Self::Preparing { done, total } if *total > 0 => {
                (*done as f32 / *total as f32).clamp(0.0, 1.0)
            }
            Self::Preparing { .. } => 0.0,
            Self::Ready => 1.0,
            _ => 0.0,
        }
    }

    pub fn is_preparing(&self) -> bool {
        matches!(self, Self::Preparing { .. } | Self::Pending)
    }
}

pub fn active() -> Option<&'static (PathBuf, PathBuf)> {
    ACTIVE.get()
}

/// The current state of the private toolchain copy.
pub fn setup() -> Setup {
    SETUP.lock().clone()
}

/// Copy the kit without holding up the window. Does nothing once it is ready.
pub fn prepare() {
    start(false);
}

/// Try again after a failure, and repair a copy that stopped partway.
pub fn retry() {
    start(true);
}

/// Synchronous copy, for the command line where no window can show progress.
pub fn initialize() -> io::Result<()> {
    let result = install();
    *SETUP.lock() = state(&result);
    result.map(|_| ())
}

fn state(result: &io::Result<bool>) -> Setup {
    match result {
        Ok(true) => Setup::Ready,
        Ok(false) => Setup::Absent,
        Err(error) => Setup::Failed(error.to_string()),
    }
}

fn start(force: bool) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    if !force && matches!(setup(), Setup::Ready) {
        RUNNING.store(false, Ordering::SeqCst);
        return;
    }
    let spawned = thread::Builder::new().name("starter-kit".into()).spawn(|| {
        let result = install();
        RUNNING.store(false, Ordering::SeqCst);
        *SETUP.lock() = state(&result);
    });
    if let Err(error) = spawned {
        RUNNING.store(false, Ordering::SeqCst);
        *SETUP.lock() = Setup::Failed(format!("Could not start the copy: {error}"));
    }
}

/// `true` when a kit was found and is now in place, `false` when this build has
/// no kit beside the executable.
fn install() -> io::Result<bool> {
    let Some((cli, root, parent)) = locate()? else {
        return Ok(false);
    };
    let dest = seed(&root, &parent, &mut |done, total| {
        *SETUP.lock() = Setup::Preparing { done, total };
    })?;
    let _ = ACTIVE.set((cli, dest));
    Ok(true)
}

fn locate() -> io::Result<Option<(PathBuf, PathBuf, PathBuf)>> {
    let root = std::env::current_exe()?.with_file_name("starter");
    if !root.join("manifest.json").is_file() {
        return Ok(None);
    }
    let cli = root.join(format!("arduino-cli{}", std::env::consts::EXE_SUFFIX));
    if !cli.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Bundled Arduino CLI missing",
        ));
    }
    let parent = std::env::var_os("KILN_STARTER_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            let data = directories::ProjectDirs::from("studio", "kiln", "kiln")?
                .data_local_dir()
                .to_owned();
            // The compilers in the kit cannot start their own parts from a
            // folder with other letters, so the kit goes to a plain one.
            Some(match crate::plain::folder() {
                Some(plain) if !crate::plain::is_plain(&data) => plain.to_owned(),
                _ => data,
            })
        })
        .ok_or_else(|| io::Error::other("Cannot find user data folder"))?;
    Ok(Some((cli, root, parent)))
}

/// Put the kit in `parent/arduino-v1`, keeping anything the user added there.
///
/// The manifest names the kit: the same manifest means the copy is current, a
/// different one means a newer kit arrived and its files are written over the
/// old ones. A folder without a manifest is a copy that was interrupted, so it
/// is made again from the kit.
fn seed(root: &Path, parent: &Path, progress: &mut impl FnMut(u64, u64)) -> io::Result<PathBuf> {
    let dest = parent.join("arduino-v1");
    let source = fs::read(root.join("manifest.json"))?;
    if let Ok(installed) = fs::read(dest.join("manifest.json")) {
        if installed == source {
            // The same kit: nothing to do, or fill in a part that went missing
            // without touching the packages the user installed beside it.
            if !present(&dest) {
                copy(root, &dest, progress)?;
            }
            return Ok(dest);
        }
        copy(root, &dest, progress)?;
        fs::write(dest.join("manifest.json"), &source)?;
        return Ok(dest);
    }
    // No manifest means a copy that was interrupted, so make it again.
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(parent)?;
    let tmp = tempfile::tempdir_in(parent)?;
    copy(root, tmp.path(), progress)?;
    fs::write(tmp.path().join("manifest.json"), &source)?;
    fs::rename(tmp.path(), &dest)?;
    Ok(dest)
}

/// Both parts are there, so only the manifest decides whether it is current.
fn present(dest: &Path) -> bool {
    PARTS.iter().all(|name| dest.join(name).is_dir())
}

fn copy(from: &Path, to: &Path, progress: &mut impl FnMut(u64, u64)) -> io::Result<()> {
    let mut total = 0;
    for name in PARTS {
        total += bytes(&from.join(name))?;
    }
    progress(0, total);
    let mut done = 0;
    for name in PARTS {
        copy_tree(&from.join(name), &to.join(name), &mut done, total, progress)?;
    }
    Ok(())
}

fn bytes(path: &Path) -> io::Result<u64> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return Ok(if meta.is_symlink() { 0 } else { meta.len() });
    }
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        total += bytes(&entry?.path())?;
    }
    Ok(total)
}

fn copy_tree(
    from: &Path,
    to: &Path,
    done: &mut u64,
    total: u64,
    progress: &mut impl FnMut(u64, u64),
) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let p = e.path();
        let dst = to.join(e.file_name());
        let kind = e.file_type()?;
        if kind.is_dir() {
            copy_tree(&p, &dst, done, total, progress)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            {
                let target = fs::read_link(&p)?;
                if fs::read_link(&dst).ok().as_ref() != Some(&target) {
                    std::os::unix::fs::symlink(target, &dst)?;
                }
            }
            #[cfg(not(unix))]
            return Err(io::Error::other("Unexpected starter link"));
        } else {
            let size = fs::copy(&p, &dst)?;
            *done += size;
            progress(*done, total);
        }
    }
    Ok(())
}

/// Point a tool path at the bundled CLI when it names the system one, or an
/// older copy of this kit. The move of a portable folder is repaired here.
pub fn adopt(cli: &mut PathBuf) {
    let Some((bundled, _)) = active() else {
        return;
    };
    if uses_bundled_cli(cli, bundled) {
        *cli = bundled.clone();
    }
}

fn uses_bundled_cli(cli: &Path, bundled: &Path) -> bool {
    cli == Path::new("arduino-cli")
        || cli.parent().is_some_and(|root| {
            root.file_name().is_some_and(|name| name == "starter")
                && (!cli.exists()
                    || (cli.file_name() == bundled.file_name()
                        && root.join("manifest.json").is_file()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kit(manifest: &str, core: &str) -> tempfile::TempDir {
        let src = tempfile::tempdir().unwrap();
        for d in PARTS {
            fs::create_dir(src.path().join(d)).unwrap();
        }
        fs::write(src.path().join("manifest.json"), manifest).unwrap();
        fs::write(src.path().join("data/core"), core).unwrap();
        fs::write(src.path().join("data/cli"), "binary").unwrap();
        src
    }

    fn seed_quiet(root: &Path, parent: &Path) -> io::Result<PathBuf> {
        seed(root, parent, &mut |_, _| {})
    }

    #[test]
    fn an_existing_older_bundle_yields_to_the_current_one() {
        let folder = tempfile::tempdir().unwrap();
        let starter = folder.path().join("starter");
        fs::create_dir(&starter).unwrap();
        let name = format!("arduino-cli{}", std::env::consts::EXE_SUFFIX);
        let old_cli = starter.join(&name);
        fs::write(&old_cli, "").unwrap();
        fs::write(starter.join("manifest.json"), "{}").unwrap();
        let current_cli = folder.path().join("current/starter").join(&name);
        assert!(uses_bundled_cli(&old_cli, &current_cli));
        assert!(!uses_bundled_cli(&folder.path().join(name), &current_cli));
    }

    #[test]
    fn seeds_once_preserving_installed_packages() {
        let src = kit("{}", "original");
        let home = tempfile::tempdir().unwrap();
        let dest = seed_quiet(src.path(), home.path()).unwrap();
        let file = dest.join("data/core");
        assert_eq!(fs::read_to_string(&file).unwrap(), "original");
        fs::write(&file, "upgrade").unwrap();
        seed_quiet(src.path(), home.path()).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "upgrade");
    }

    #[test]
    fn a_newer_kit_replaces_bundled_files_and_keeps_user_libraries() {
        let src = kit("{\"kit\":1}", "first");
        let home = tempfile::tempdir().unwrap();
        let dest = seed_quiet(src.path(), home.path()).unwrap();
        let mine = dest.join("user/libraries/Mine/Mine.h");
        fs::create_dir_all(mine.parent().unwrap()).unwrap();
        fs::write(&mine, "// mine").unwrap();
        fs::write(dest.join("data/core"), "edited").unwrap();

        fs::write(src.path().join("manifest.json"), "{\"kit\":2}").unwrap();
        fs::write(src.path().join("data/core"), "second").unwrap();
        let again = seed_quiet(src.path(), home.path()).unwrap();

        assert_eq!(again, dest);
        assert_eq!(
            fs::read_to_string(dest.join("data/core")).unwrap(),
            "second",
            "the newer kit wins"
        );
        assert_eq!(fs::read_to_string(&mine).unwrap(), "// mine");
        assert_eq!(
            fs::read_to_string(dest.join("manifest.json")).unwrap(),
            "{\"kit\":2}"
        );
    }

    #[test]
    fn an_interrupted_copy_is_made_again() {
        let src = kit("{\"kit\":1}", "fresh");
        let home = tempfile::tempdir().unwrap();
        let broken = home.path().join("arduino-v1");
        fs::create_dir_all(broken.join("data")).unwrap();
        fs::write(broken.join("data/core"), "half a file").unwrap();
        let dest = seed_quiet(src.path(), home.path()).unwrap();
        assert_eq!(dest, broken);
        assert_eq!(fs::read_to_string(dest.join("data/core")).unwrap(), "fresh");
        assert!(dest.join("manifest.json").is_file());
        let leftovers = fs::read_dir(home.path())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path() != dest)
            .count();
        assert_eq!(leftovers, 0, "no half-written copy is left behind");
    }

    #[test]
    fn a_missing_part_is_filled_in_without_losing_installed_packages() {
        let src = kit("{\"kit\":1}", "bundled");
        let home = tempfile::tempdir().unwrap();
        let dest = seed_quiet(src.path(), home.path()).unwrap();
        let mine = dest.join("data/packages/third-party/core.txt");
        fs::create_dir_all(mine.parent().unwrap()).unwrap();
        fs::write(&mine, "installed later").unwrap();
        // Something removed the user folder, but the data folder is wanted.
        fs::remove_dir_all(dest.join("user")).unwrap();

        let again = seed_quiet(src.path(), home.path()).unwrap();

        assert_eq!(again, dest);
        assert!(dest.join("user").is_dir(), "the missing part is back");
        assert_eq!(fs::read_to_string(&mine).unwrap(), "installed later");
        assert_eq!(
            fs::read_to_string(dest.join("data/core")).unwrap(),
            "bundled"
        );
    }

    #[test]
    fn progress_covers_the_copied_bytes() {
        let src = kit("{}", "0123456789");
        let home = tempfile::tempdir().unwrap();
        let mut seen = Vec::new();
        seed(src.path(), home.path(), &mut |done, total| {
            seen.push((done, total))
        })
        .unwrap();
        let (done, total) = *seen.last().unwrap();
        assert_eq!(done, total, "the bar finishes where it should");
        assert_eq!(total, 16, "core and cli");
        assert_eq!(seen.first(), Some(&(0, total)));
        assert!(seen.windows(2).all(|w| w[0].0 <= w[1].0));
    }
}
