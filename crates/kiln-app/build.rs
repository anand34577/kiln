#[cfg(windows)]
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon/kiln.ico");

    #[cfg(windows)]
    embed_icon();
}

/// Attach the product icon to the executable so Explorer and the taskbar show it.
///
/// This is best effort: a machine without the Windows resource compiler still
/// builds, and the window icon set at runtime is unaffected.
#[cfg(windows)]
fn embed_icon() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let icon = manifest.join("../../assets/icon/kiln.ico");
    let Ok(icon) = absolute(&icon) else {
        println!(
            "cargo:warning=application icon is missing at {}",
            icon.display()
        );
        return;
    };
    let Ok(out_dir) = std::env::var("OUT_DIR") else {
        return;
    };
    let script = Path::new(&out_dir).join("kiln.rc");
    // Forward slashes: the resource compiler reads `\a`, `\b`, `\n` and friends
    // as escape sequences inside a quoted string, which mangles Windows paths.
    let icon = icon.to_string_lossy().replace('\\', "/");
    if std::fs::write(&script, format!("1 ICON \"{icon}\"\n")).is_err() {
        return;
    }
    match embed_resource::compile(&script, embed_resource::NONE) {
        embed_resource::CompilationResult::Failed(reason) => {
            println!("cargo:warning=could not embed the application icon: {reason}");
        }
        embed_resource::CompilationResult::NotAttempted(reason) => {
            println!("cargo:warning=skipped the application icon: {reason}");
        }
        _ => {}
    }
}

/// Absolute path without the `\\?\` verbatim prefix, which the resource
/// compiler rejects.
#[cfg(windows)]
fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    let path = std::fs::canonicalize(path)?;
    let text = path.to_string_lossy();
    let trimmed = text
        .strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or_else(|| text.into_owned());
    Ok(PathBuf::from(trimmed))
}
