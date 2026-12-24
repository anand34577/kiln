use std::{collections::BTreeMap, path::PathBuf, process::Stdio, time::Duration};

use kiln_core::{JobHandle, OutputStream};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};
use tokio_util::sync::CancellationToken;

use crate::{BuildError, Result};

#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: BTreeMap<String, String>,
}

impl CommandSpec {
    pub(crate) fn secret_headers(mut self, path: Option<&std::path::Path>) -> Result<Self> {
        if let Some(path) = path {
            for name in ["CPLUS_INCLUDE_PATH", "C_INCLUDE_PATH"] {
                let mut dirs = vec![path.to_owned()];
                if let Some(current) = std::env::var_os(name) {
                    dirs.extend(std::env::split_paths(&current));
                }
                let joined = std::env::join_paths(dirs)
                    .map_err(|e| BuildError::InvalidRequest(e.to_string()))?;
                self = self.env(name, joined.to_string_lossy());
            }
        }
        Ok(self)
    }

    pub fn new(program: impl Into<PathBuf>) -> Self {
        let program = program.into();
        let mut env = BTreeMap::new();
        if let Some((cli, root)) = kiln_core::starter::active() {
            if cli == &program {
                for (name, folder) in [
                    ("DATA", "data"),
                    ("USER", "user"),
                    ("DOWNLOADS", "downloads"),
                ] {
                    env.insert(
                        format!("ARDUINO_DIRECTORIES_{name}"),
                        root.join(folder).to_string_lossy().into_owned(),
                    );
                }
                env.insert("ARDUINO_UPDATER_ENABLE_NOTIFICATION".into(), "false".into());
                #[cfg(unix)]
                {
                    let runtime = root.join("data/kiln-python");
                    let bin = runtime.join("bin");
                    if bin.join("python3").is_file() {
                        let path =
                            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
                        let entries = std::iter::once(bin).chain(std::env::split_paths(&path));
                        if let Ok(path) = std::env::join_paths(entries) {
                            env.insert("PATH".into(), path.to_string_lossy().into_owned());
                            env.insert("PYTHONHOME".into(), runtime.to_string_lossy().into_owned());
                            env.insert("PYTHONPATH".into(), String::new());
                            env.insert("PYTHONNOUSERSITE".into(), "1".into());
                            env.insert("PYTHONDONTWRITEBYTECODE".into(), "1".into());
                        }
                    }
                }
            }
        }
        // Compilers also write to the temporary folder, so it needs a plain path.
        let temp = std::env::temp_dir();
        if !kiln_core::plain::is_plain(&temp) {
            let temp = kiln_core::plain::place(&temp, "temp");
            if std::fs::create_dir_all(&temp).is_ok() {
                for name in ["TEMP", "TMP"] {
                    env.insert(name.into(), temp.to_string_lossy().into_owned());
                }
            }
        }
        Self {
            program,
            args: Vec::new(),
            cwd: None,
            env,
        }
    }

    pub fn arg(mut self, argument: impl Into<String>) -> Self {
        self.args.push(argument.into());
        self
    }

    pub fn args<I, S>(mut self, arguments: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(arguments.into_iter().map(Into::into));
        self
    }

    pub fn cwd(mut self, directory: impl Into<PathBuf>) -> Self {
        self.cwd = Some(directory.into());
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }
}

#[derive(Clone, Debug)]
pub struct ProcessResult {
    pub success: bool,
    pub code: Option<i32>,
    pub output: String,
    pub duration: Duration,
}

pub async fn run_capture(spec: &CommandSpec) -> Result<ProcessResult> {
    run_streaming(spec, None, CancellationToken::new()).await
}

/// The first line a tool prints about itself.
pub(crate) async fn tool_version(spec: CommandSpec) -> Result<String> {
    let result = run_capture(&spec).await?;
    if !result.success {
        return Err(BuildError::Backend(result.output));
    }
    let line = result.output.lines().find(|line| !line.trim().is_empty());
    Ok(line.unwrap_or("Found").trim().to_owned())
}

fn prepare(spec: &CommandSpec) -> Command {
    let mut command = Command::new(&spec.program);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    command
        .kill_on_drop(true)
        .args(&spec.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .envs(&spec.env);
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    command
}

/// Board discovery can return tens of MB of metadata. Keep diagnostics off
/// the JSON stream and avoid allocating a String for every line.
pub(crate) async fn capture_json(spec: &CommandSpec) -> Result<Vec<u8>> {
    let result = prepare(spec)
        .output()
        .await
        .map_err(|error| BuildError::Process {
            program: spec.program.display().to_string(),
            message: error.to_string(),
        })?;
    if !result.status.success() {
        let message = if result.stderr.is_empty() {
            result.stdout
        } else {
            result.stderr
        };
        return Err(BuildError::Backend(
            String::from_utf8_lossy(&message).into_owned(),
        ));
    }
    Ok(result.stdout)
}

/// Run a program without a shell and stream both output pipes until EOF.
pub async fn run_streaming(
    spec: &CommandSpec,
    job: Option<JobHandle>,
    cancellation: CancellationToken,
) -> Result<ProcessResult> {
    let started = std::time::Instant::now();
    let mut command = prepare(spec);
    let mut child = command.spawn().map_err(|error| BuildError::Process {
        program: spec.program.display().to_string(),
        message: error.to_string(),
    })?;
    let stdout = child.stdout.take().ok_or_else(|| BuildError::Process {
        program: spec.program.display().to_string(),
        message: "stdout was not captured".into(),
    })?;
    let stderr = child.stderr.take().ok_or_else(|| BuildError::Process {
        program: spec.program.display().to_string(),
        message: "stderr was not captured".into(),
    })?;
    // Bytes, not text: a compiler repeats whatever the source holds, and one
    // character in an older encoding must not end the build. The buffers live
    // outside the loop, so a line read in parts is never lost.
    let (mut stdout, mut stderr) = (BufReader::new(stdout), BufReader::new(stderr));
    let (mut stdout_line, mut stderr_line) = (Vec::new(), Vec::new());
    let mut stdout_open = true;
    let mut stderr_open = true;
    let mut waited = false;
    let mut status = None;
    let mut output = String::new();

    loop {
        tokio::select! {
            _ = cancellation.cancelled() => {
                let _ = child.kill().await;
                return Err(BuildError::Cancelled);
            }
            read = stdout.read_until(b'\n', &mut stdout_line), if stdout_open => {
                stdout_open = read? > 0;
                record_line(&job, &mut output, OutputStream::Stdout, &mut stdout_line);
            }
            read = stderr.read_until(b'\n', &mut stderr_line), if stderr_open => {
                stderr_open = read? > 0;
                record_line(&job, &mut output, OutputStream::Stderr, &mut stderr_line);
            }
            result = child.wait(), if !waited => {
                waited = true;
                status = Some(result?);
            }
        }
        if waited && !stdout_open && !stderr_open {
            break;
        }
    }

    let status =
        status.ok_or_else(|| BuildError::Backend("process ended without a status".into()))?;
    Ok(ProcessResult {
        success: status.success(),
        code: status.code(),
        output,
        duration: started.elapsed(),
    })
}

/// Add one finished line and empty its buffer for the next.
fn record_line(
    job: &Option<JobHandle>,
    output: &mut String,
    stream: OutputStream,
    bytes: &mut Vec<u8>,
) {
    if bytes.is_empty() {
        return;
    }
    let line = kiln_core::text::decode(bytes);
    bytes.clear();
    let line = line.strip_suffix('\n').unwrap_or(&line);
    let line = line.strip_suffix('\r').unwrap_or(line);
    output.push_str(line);
    output.push('\n');
    if let Some(job) = job {
        job.output(stream, line.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_in_an_older_encoding_is_shown() {
        let (mut output, mut bytes) = (String::new(), b"a.h:2:2: error: 25\xb0C\r\n".to_vec());
        record_line(&None, &mut output, OutputStream::Stderr, &mut bytes);
        record_line(&None, &mut output, OutputStream::Stderr, &mut bytes);
        assert_eq!(output, "a.h:2:2: error: 25°C\n");
    }

    #[tokio::test]
    async fn output_that_is_not_utf8_does_not_end_the_program() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("message.txt");
        std::fs::write(&file, b"first\ncaf\xe9\nlast").unwrap();
        let file = file.to_string_lossy().into_owned();
        let spec = if cfg!(windows) {
            CommandSpec::new("cmd").args(["/C", "type", &file])
        } else {
            CommandSpec::new("cat").arg(&file)
        };
        let result = run_capture(&spec).await.unwrap();
        assert!(result.success);
        assert_eq!(result.output, "first\ncafé\nlast\n");
    }

    #[tokio::test]
    async fn captures_stdout_and_stderr_without_a_shell() {
        let spec = if cfg!(windows) {
            CommandSpec::new("cmd").args(["/C", "echo hello&& echo error 1>&2"])
        } else {
            CommandSpec::new("sh").args(["-c", "echo hello; echo error >&2"])
        };
        let result = run_capture(&spec).await.unwrap();
        assert!(result.success);
        assert!(result.output.contains("hello"));
        assert!(result.output.contains("error"));
    }
}
