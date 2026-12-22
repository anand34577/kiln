//! A MicroPython project has a main.py entry point. Never execute it on the host.
use crate::{
    run_streaming, BackendId, BuildBackend, BuildError, BuildRequest, BuildResult, CommandSpec,
    CompileDatabase, Result, Target, UploadRequest,
};
use async_trait::async_trait;
use kiln_core::JobHandle;
use kiln_project::{Project, ProjectKind};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs, io::Read, path::Path, time::Duration};

pub struct MicroPython;
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

fn digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn invalid(message: impl Into<String>) -> BuildError {
    BuildError::InvalidRequest(message.into())
}

struct Snapshot {
    files: Vec<(String, Vec<u8>)>,
    hashes: Vec<(String, String)>,
    token: String,
}

// Limit discovery to deployment roots. Avoid walking virtual environments and
// unrelated source trees just to find a few Python modules.
fn discover(root: &Path, relative: &Path, names: &mut Vec<String>) -> Result<()> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let component = entry.file_name();
        let name = component.to_string_lossy();
        if name.starts_with('.') || name == "__pycache__" || ty.is_symlink() {
            continue;
        }
        let path = relative.join(&component);
        if ty.is_dir() && (!relative.as_os_str().is_empty() || name == "lib") {
            if path.as_os_str().len() > 117 {
                return Err(invalid(
                    "Deep lib tree. Select files explicitly in kiln-micropython.json",
                ));
            }
            discover(root, &path, names)?;
        } else if ty.is_file()
            && name.ends_with(".py")
            && !(relative.as_os_str().is_empty() && name.eq_ignore_ascii_case("boot.py"))
        {
            names.push(
                path.to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/"),
            );
            if names.len() > 64 {
                return Err(invalid(
                    "More than 64 modules. Select files in kiln-micropython.json",
                ));
            }
        }
    }
    Ok(())
}

impl Snapshot {
    fn collect(project: &Project) -> Result<Self> {
        if project.kind() != ProjectKind::MicroPython {
            return Err(invalid("Open a MicroPython project first"));
        }
        let root = project.root();
        let list = root.join("kiln-micropython.json");
        let mut names: Vec<String> = if list.is_symlink() {
            return Err(invalid("The deployment list cannot be a link"));
        } else if list.try_exists()? {
            if !list.is_file() || list.metadata()?.len() > 16384 {
                return Err(invalid(
                    "Use a JSON array of relative .py paths up to 16 KB",
                ));
            }
            serde_json::from_slice(&fs::read(list)?)?
        } else {
            let mut names = Vec::new();
            discover(root, Path::new(""), &mut names)?;
            names
        };
        if !names.iter().any(|n| n == "main.py") || names.len() > 64 {
            return Err(invalid(
                "Include main.py and at most 63 other Python files in kiln-micropython.json",
            ));
        }
        names.sort_by_key(|n| (n == "main.py", n.clone()));
        let mut seen = BTreeSet::new();
        let mut left = 2_000_000u64;
        let mut files = Vec::new();
        let mut hashes = Vec::new();
        for name in names {
            let stem = name
                .strip_suffix(".py")
                .ok_or_else(|| invalid("Only .py files are supported"))?;
            if name.starts_with('-')
                || name.len() > 120
                || !seen.insert(name.to_ascii_lowercase())
                || stem.split('/').any(|p| {
                    p.is_empty()
                        || !p
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
            {
                return Err(invalid(format!("Unsafe or duplicate module {name}. Use simple relative names in kiln-micropython.json")));
            }
            let mut path = root.to_owned();
            for part in name.split('/') {
                path.push(part);
                if path.is_symlink() {
                    return Err(invalid(format!("Linked module {name}")));
                }
            }
            let path = project.resolve(&name).map_err(|e| invalid(e.to_string()))?;
            if !path.is_file() {
                return Err(invalid(format!("Missing module {name}")));
            }
            let mut data = Vec::new();
            fs::File::open(path)?
                .take(left + 1)
                .read_to_end(&mut data)?;
            left = left
                .checked_sub(data.len() as u64)
                .ok_or_else(|| invalid("Deployment exceeds 2 MB"))?;
            hashes.push((name.clone(), digest(&data)));
            files.push((name, data));
        }
        let token = digest(&serde_json::to_vec(&hashes)?);
        Ok(Self {
            files,
            hashes,
            token,
        })
    }

    fn stage(&self, root: &Path) -> Result<CommandSpec> {
        const CHECK: &str = "import sys
for name in sys.argv[1:]:
    with open(name,'rb') as stream:
        compile(stream.read(), name, 'exec')
    print(name + ' passed the host Python syntax check')";
        let mut check = CommandSpec::new(PYTHON)
            .cwd(root)
            .args(["-I", "-S", "-c", CHECK]);
        for (name, bytes) in &self.files {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, bytes)?;
            check = check.arg(name);
        }
        Ok(check)
    }

    fn confirmed(&self, output: &str) -> bool {
        let receipt = format!("Kiln verified {}", self.token);
        output.lines().any(|line| line.trim() == receipt)
    }

    fn transfer(&self, root: &Path, port: &str) -> Result<CommandSpec> {
        for (file, phase) in [("prepare.mpy.txt", "True"), ("commit.mpy.txt", "False")] {
            fs::write(
                root.join(file),
                format!(
                    "files={}\ntoken='{}'\npreparing={phase}\n{}",
                    serde_json::to_string(&self.hashes)?,
                    self.token,
                    include_str!("mp_transaction.py")
                ),
            )?;
        }
        let mut cmd = CommandSpec::new("mpremote").cwd(root).args([
            "connect",
            port,
            "run",
            "prepare.mpy.txt",
        ]);
        for (i, (name, _)) in self.files.iter().enumerate() {
            cmd = cmd.args(["+", "fs", "cp", name, &format!(":.kiln-transfer/{i}")]);
        }
        Ok(cmd.args(["+", "run", "commit.mpy.txt"]))
    }
}

/// The review token covers both the ordered destination names and the bytes.
pub fn plan(project: &Project) -> Result<serde_json::Value> {
    let snapshot = Snapshot::collect(project)?;
    let files:Vec<_>=snapshot.files.iter().zip(&snapshot.hashes).map(|((name,data),(_,hash))|{
        serde_json::json!({"path":name,"bytes":data.len(),"sha256":hash})
    }).collect();
    Ok(
        serde_json::json!({"files":files,"sha256":snapshot.token,"bytes":snapshot.files.iter().map(|(_,data)|data.len()).sum::<usize>()}),
    )
}

impl MicroPython {
    async fn process(&self, r: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        let project = Project::open(&r.project_root)
            .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
        if project.kind() != ProjectKind::MicroPython || r.target != Target::micropython() {
            return Err(BuildError::InvalidRequest(
                "Select a MicroPython project containing main.py".into(),
            ));
        }
        let _lock = crate::backend::project_lock(project.root())?;
        let snapshot = Snapshot::collect(&project)?;
        if r.upload && r.python_digest.as_ref() != Some(&snapshot.token) {
            return Err(invalid(
                "Review the current MicroPython files again with micropython_plan before uploading",
            ));
        }
        let temp = tempfile::tempdir()?;
        let check = snapshot.stage(temp.path())?;
        let mut result = run_streaming(&check, Some(job.clone()), job.cancellation()).await?;
        if result.success && r.upload {
            let port = r
                .port
                .as_deref()
                .ok_or_else(|| BuildError::InvalidRequest("Choose a serial port".into()))?;
            let _lease = kiln_serial::identity::reserve(port)
                .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
            let ports = kiln_serial::available_ports()
                .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
            if !ports.iter().any(|p| p.name == port) {
                return Err(BuildError::InvalidRequest(
                    "Select a connected serial port for MicroPython".into(),
                ));
            }
            if let Some(id) = &r.usb_id {
                kiln_serial::identity::check(&ports, port, id)
                    .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
            }
            if job.is_cancelled() {
                return Err(BuildError::Cancelled);
            }
            let copy = snapshot.transfer(temp.path(), port)?;
            let upload = tokio::time::timeout(
                Duration::from_secs(300),
                run_streaming(&copy, Some(job.clone()), job.cancellation()),
            )
            .await
            .map_err(|_| {
                BuildError::Backend(
                    "MicroPython transfer timed out. Retry the same reviewed files before resetting.".into(),
                )
            })??;
            result.output.push_str(&upload.output);
            result.duration += upload.duration;
            result.success = upload.success && snapshot.confirmed(&upload.output);
            result.output.push_str(if result.success {
                "\nFiles verified on the device. Reset the board to start main.py."
            }else{
                "\nTransfer incomplete. Inspect .kiln-transfer or retry the same files before resetting."
            });
        }
        Ok(BuildResult {
            success: result.success,
            output: result.output,
            diagnostics: vec![],
            size: Default::default(),
            artifacts: vec![],
            build_dir: r.build_dir,
            duration: result.duration,
        })
    }
}

#[async_trait]
impl BuildBackend for MicroPython {
    fn id(&self) -> BackendId {
        BackendId::MicroPython
    }
    async fn detect(&self, root: &Path) -> Option<ProjectKind> {
        Project::open(root)
            .ok()
            .map(|p| p.kind())
            .filter(|k| *k == ProjectKind::MicroPython)
    }
    async fn version(&self) -> Result<String> {
        crate::process::tool_version(CommandSpec::new(PYTHON).args(["-I", "--version"])).await
    }
    async fn targets(&self, _: &Path) -> Result<Vec<Target>> {
        Ok(vec![Target::micropython()])
    }
    async fn build(&self, r: BuildRequest, job: JobHandle) -> Result<BuildResult> {
        let result = self.process(r, job.clone()).await;
        crate::arduino::finish_job(&job, &result);
        result
    }
    async fn upload(&self, _: UploadRequest, job: JobHandle) -> Result<BuildResult> {
        let result = Err(BuildError::InvalidRequest(
            "Use build with upload to syntax-check and deploy reviewed files".into(),
        ));
        crate::arduino::finish_job(&job, &result);
        result
    }
    async fn clean(&self, _: &Project, _: &Target) -> Result<()> {
        Ok(())
    }
    async fn compile_db(&self, _: &BuildRequest) -> Result<CompileDatabase> {
        Err(BuildError::InvalidRequest(
            "MicroPython does not use a C++ compilation database".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_limits_and_explicit_selection() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        fs::create_dir(root.join("lib")).unwrap();
        for name in [
            "main.py",
            "boot.py",
            "lib/motor.py",
            "wifi.py",
            ".secret.py",
        ] {
            fs::write(root.join(name), "pass").unwrap();
        }
        let p = Project::open(root).unwrap();
        let snapshot = Snapshot::collect(&p).unwrap();
        assert_eq!(
            snapshot
                .files
                .iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>(),
            ["lib/motor.py", "wifi.py", "main.py"]
        );
        assert!(!snapshot.confirmed("Kiln verified other"));
        assert!(!snapshot.confirmed("success"));
        assert!(snapshot.confirmed(&format!("copied\nKiln verified {}\r\n", snapshot.token)));
        let stage = tempfile::tempdir().unwrap();
        snapshot.stage(stage.path()).unwrap();
        let cmd = snapshot.transfer(stage.path(), "COM1").unwrap();
        assert_eq!(cmd.args.last().unwrap(), "commit.mpy.txt");
        assert_eq!(
            fs::read(stage.path().join("lib/motor.py")).unwrap(),
            b"pass"
        );
        let list = root.join("kiln-micropython.json");
        for data in [
            r#"["main.py","../x.py"]"#,
            r#"["wifi.py"]"#,
            r#"["main.py","MAIN.py"]"#,
            r#"["main.py","missing.py"]"#,
        ] {
            fs::write(&list, data).unwrap();
            assert!(plan(&p).is_err());
        }
        fs::write(&list, r#"["main.py","boot.py"]"#).unwrap();
        assert_eq!(plan(&p).unwrap()["files"][0]["path"], "boot.py");
        fs::write(root.join("boot.py"), vec![0; 2_000_000]).unwrap();
        assert!(plan(&p).is_err());
    }
}
