//! What a build depended on, kept beside it.
//!
//! A verify that finds every input as it was, and every artifact where it was
//! left, answers from the last build instead of running one. The record lives
//! in `.kiln/stamp.json`, so it holds across restarts.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use kiln_build::{BuildRequest, BuildResult, SizeReport, Target};
use serde::{Deserialize, Serialize};

const PATH: &str = ".kiln/stamp.json";
/// Debug builds are kept apart: they are compiled differently and must not
/// answer for the plain verify.
const DEBUG_PATH: &str = ".kiln/debug-stamp.json";

/// Arduino CLI's incremental objects belong to an exact board and CLI.
pub(crate) fn arduino_cache(root: &Path, target: &Target, cli: &Path) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    target.fqbn.hash(&mut hasher);
    cli.hash(&mut hasher);
    kiln_build::work_folder(root)
        .join("arduino")
        .join(format!("{:016x}", hasher.finish()))
}

fn modified(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|at| at.duration_since(SystemTime::UNIX_EPOCH).ok())
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
        .unwrap_or(0)
}

/// Folders that hold what a build makes, not what it reads.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules" | "build" | "dist")
}

/// Everything a build reads, folded into one number: the target, the settings
/// that change the compiler's work, and every file with its size and time.
///
/// Files outside the project, such as libraries the sketch includes, are not
/// part of it: a change there is made visible with Rebuild.
pub(crate) fn inputs(request: &BuildRequest) -> u64 {
    let mut hasher = DefaultHasher::new();
    request.target.id.hash(&mut hasher);
    request.target.fqbn.hash(&mut hasher);
    request.target.environment.hash(&mut hasher);
    request.build_dir.hash(&mut hasher);
    request.verbose.hash(&mut hasher);
    request.warnings.hash(&mut hasher);
    request.jobs.hash(&mut hasher);
    request.optimize_for_debug.hash(&mut hasher);
    request.export_binaries.hash(&mut hasher);
    request.secret_include.hash(&mut hasher);
    let mut files = Vec::new();
    walk(&request.project_root, Path::new(""), &mut files);
    files.sort();
    for (path, size, time) in files {
        path.hash(&mut hasher);
        size.hash(&mut hasher);
        time.hash(&mut hasher);
    }
    hasher.finish()
}

/// The files under `root` with their sizes and times, relative to it.
fn walk(root: &Path, under: &Path, into: &mut Vec<(String, u64, u64)>) {
    let Ok(entries) = fs::read_dir(root.join(under)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skipped(&name) {
            continue;
        }
        let relative = under.join(&name);
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            walk(root, &relative, into);
            continue;
        }
        into.push((
            relative.to_string_lossy().into_owned(),
            meta.len(),
            modified(&meta),
        ));
    }
}

/// Where an artifact was, and what it looked like when the build ended.
#[derive(Clone, Serialize, Deserialize)]
struct Artifact {
    path: PathBuf,
    size: u64,
    time: u64,
}

/// The record of one successful build.
#[derive(Serialize, Deserialize)]
pub(crate) struct Stamp {
    inputs: u64,
    target: String,
    name: String,
    build_dir: PathBuf,
    flash_used: Option<u64>,
    flash_total: Option<u64>,
    ram_used: Option<u64>,
    ram_total: Option<u64>,
    seconds: f32,
    artifacts: Vec<Artifact>,
}

impl Stamp {
    /// The build this record stands for, as if it had just finished.
    pub(crate) fn result(&self) -> BuildResult {
        BuildResult {
            success: true,
            output: format!(
                "Nothing has changed since the last build of {}.\n\
                 The artifacts are as they were, so nothing was compiled again.\n\
                 Use Rebuild (Ctrl+Shift+R) to compile anyway.\n",
                self.name
            ),
            diagnostics: Vec::new(),
            artifacts: self
                .artifacts
                .iter()
                .map(|item| item.path.clone())
                .collect(),
            build_dir: self.build_dir.clone(),
            duration: std::time::Duration::ZERO,
            size: SizeReport {
                flash_used: self.flash_used,
                flash_total: self.flash_total,
                ram_used: self.ram_used,
                ram_total: self.ram_total,
            },
        }
    }

    /// How long the build that made these artifacts took.
    pub(crate) fn seconds(&self) -> f32 {
        self.seconds
    }
}

/// One record per target, so a set of boards is not rebuilt for each other.
#[derive(Default, Serialize, Deserialize)]
struct Records {
    builds: Vec<Stamp>,
}

/// Targets remembered at once. A matrix of boards fits, a long list does not.
const KEPT: usize = 12;

fn records(root: &Path, name: &str) -> Records {
    fs::read(root.join(name))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// The record of a plain build whose inputs and artifacts are as they were.
pub(crate) fn check(root: &Path, request: &BuildRequest) -> Option<Stamp> {
    check_in(root, PATH, request)
}

/// The same, for the build a debugger runs.
pub(crate) fn check_debug(root: &Path, request: &BuildRequest) -> Option<Stamp> {
    check_in(root, DEBUG_PATH, request)
}

fn check_in(root: &Path, name: &str, request: &BuildRequest) -> Option<Stamp> {
    let stamp = records(root, name)
        .builds
        .into_iter()
        .rev()
        .find(|stamp| stamp.target == request.target.id)?;
    if stamp.inputs != inputs(request) || stamp.artifacts.is_empty() {
        return None;
    }
    if !stamp.artifacts.iter().all(unchanged) {
        return None;
    }
    Some(stamp)
}

fn unchanged(item: &Artifact) -> bool {
    let Ok(meta) = fs::metadata(&item.path) else {
        return false;
    };
    meta.is_file() && meta.len() == item.size && modified(&meta) == item.time
}

/// Remember a build that succeeded.
pub(crate) fn write(
    root: &Path,
    inputs: u64,
    target: &Target,
    build: &BuildResult,
) -> io::Result<()> {
    write_in(root, PATH, inputs, target, build)
}

/// Remember a debug build, which a plain verify does not answer for.
pub(crate) fn write_debug(
    root: &Path,
    inputs: u64,
    target: &Target,
    build: &BuildResult,
) -> io::Result<()> {
    write_in(root, DEBUG_PATH, inputs, target, build)
}

fn write_in(
    root: &Path,
    name: &str,
    inputs: u64,
    target: &Target,
    build: &BuildResult,
) -> io::Result<()> {
    if !build.success || build.artifacts.is_empty() {
        return Ok(());
    }
    let artifacts: Vec<Artifact> = build
        .artifacts
        .iter()
        .filter_map(|path| {
            let meta = fs::metadata(path).ok()?;
            Some(Artifact {
                path: path.clone(),
                size: meta.len(),
                time: modified(&meta),
            })
        })
        .collect();
    if artifacts.is_empty() {
        return Ok(());
    }
    let stamp = Stamp {
        inputs,
        target: target.id.clone(),
        name: target.name.clone(),
        build_dir: build.build_dir.clone(),
        flash_used: build.size.flash_used,
        flash_total: build.size.flash_total,
        ram_used: build.size.ram_used,
        ram_total: build.size.ram_total,
        seconds: build.duration.as_secs_f32(),
        artifacts,
    };
    let mut all = records(root, name);
    all.builds.retain(|known| known.target != stamp.target);
    all.builds.push(stamp);
    let extra = all.builds.len().saturating_sub(KEPT);
    all.builds.drain(..extra);
    fs::create_dir_all(root.join(".kiln"))?;
    let path = root.join(name);
    let temporary = path.with_extension("tmp");
    serde_json::to_writer(fs::File::create(&temporary)?, &all)?;
    fs::rename(temporary, path)?;
    Ok(())
}

/// Forget the record, so the next verify compiles.
pub(crate) fn forget(root: &Path) {
    let _ = fs::remove_file(root.join(PATH));
    let _ = fs::remove_file(root.join(DEBUG_PATH));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("Blink.ino"), "void setup() {}\n").unwrap();
        fs::create_dir(directory.path().join("src")).unwrap();
        fs::write(directory.path().join("src/motor.cpp"), "int speed;\n").unwrap();
        // What a build leaves behind is not an input.
        fs::create_dir(directory.path().join(".kiln")).unwrap();
        fs::write(directory.path().join(".kiln/build.o"), "output").unwrap();
        directory
    }

    fn request(root: &Path) -> BuildRequest {
        BuildRequest::new(
            root.to_path_buf(),
            Target::arduino("arduino:avr:uno", "Uno"),
        )
    }

    fn built(root: &Path) -> BuildResult {
        let artifact = root.join("Blink.ino.elf");
        fs::write(&artifact, "elf").unwrap();
        BuildResult {
            success: true,
            output: String::new(),
            diagnostics: Vec::new(),
            artifacts: vec![artifact],
            build_dir: root.join(".kiln/build"),
            duration: std::time::Duration::from_millis(1500),
            size: SizeReport {
                flash_used: Some(924),
                flash_total: Some(32256),
                ram_used: Some(9),
                ram_total: Some(2048),
            },
        }
    }

    #[test]
    fn a_changed_sketch_is_a_changed_build() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        let before = inputs(&request);
        fs::write(root.join("src/motor.cpp"), "int faster;\n").unwrap();
        assert_ne!(before, inputs(&request));
        // A file the build made does not count.
        fs::write(root.join(".kiln/build.o"), "different").unwrap();
        assert_ne!(before, inputs(&request));
    }

    #[test]
    fn the_same_inputs_and_artifacts_answer_for_the_build() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        let build = built(root);
        write(root, inputs(&request), &request.target, &build).unwrap();
        let stamp = check(root, &request).expect("not reused");
        let result = stamp.result();
        assert_eq!(result.size.flash_used, Some(924));
        assert!(result.artifacts[0].ends_with("Blink.ino.elf"));
        assert!(stamp.seconds() > 1.0);
    }

    #[test]
    fn an_artifact_that_changed_is_a_rebuild() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        let build = built(root);
        write(root, inputs(&request), &request.target, &build).unwrap();
        fs::remove_file(root.join("Blink.ino.elf")).unwrap();
        assert!(check(root, &request).is_none());
    }

    #[test]
    fn another_target_is_another_build() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        let build = built(root);
        write(root, inputs(&request), &request.target, &build).unwrap();
        let nano = BuildRequest::new(
            root.to_path_buf(),
            Target::arduino("arduino:avr:nano", "Nano"),
        );
        assert!(check(root, &nano).is_none());
    }

    #[test]
    fn a_set_of_boards_keeps_a_record_each() {
        let directory = project();
        let root = directory.path();
        let uno = request(root);
        let nano = BuildRequest::new(
            root.to_path_buf(),
            Target::arduino("arduino:avr:nano", "Nano"),
        );
        let build = built(root);
        write(root, inputs(&uno), &uno.target, &build).unwrap();
        write(root, inputs(&nano), &nano.target, &build).unwrap();
        // The second build did not take the first one's place.
        assert!(check(root, &uno).is_some());
        assert!(check(root, &nano).is_some());
        assert_eq!(records(root, PATH).builds.len(), 2);
    }

    #[test]
    fn no_record_and_a_forgotten_one_both_compile() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        assert!(check(root, &request).is_none());
        let build = built(root);
        write(root, inputs(&request), &request.target, &build).unwrap();
        assert!(check(root, &request).is_some());
        forget(root);
        assert!(check(root, &request).is_none());
    }

    #[test]
    fn a_debug_build_does_not_answer_for_a_plain_verify() {
        let directory = project();
        let root = directory.path();
        let plain = request(root);
        let mut debug = request(root);
        debug.build_dir = root.join(".kiln/debug");
        debug.optimize_for_debug = true;
        let build = built(root);
        write_debug(root, inputs(&debug), &debug.target, &build).unwrap();
        assert!(check_debug(root, &debug).is_some());
        assert!(
            check(root, &plain).is_none(),
            "answered with the debug build"
        );
        // And a plain build does not answer for the debugger either.
        forget(root);
        write(root, inputs(&plain), &plain.target, &build).unwrap();
        assert!(check_debug(root, &debug).is_none());
    }

    #[test]
    fn a_failed_build_is_not_remembered() {
        let directory = project();
        let root = directory.path();
        let request = request(root);
        let mut build = built(root);
        build.success = false;
        write(root, inputs(&request), &request.target, &build).unwrap();
        assert!(check(root, &request).is_none());
    }
}
