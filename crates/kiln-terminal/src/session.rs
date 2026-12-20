//! A shell command line inside a pseudo terminal.

use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use parking_lot::Mutex;
use portable_pty::{native_pty_system, Child, CommandBuilder, PtySize};
use tracing::{debug, warn};
use vt100::{Parser, Screen};

use crate::error::{Result, TerminalError};

/// Rows kept above the visible screen for scrolling back.
pub const SCROLLBACK: usize = 2_000;

/// The shell to start when the user has not configured one.
///
/// On Windows an interactive PowerShell prompt is the closest thing to a
/// first-class terminal; on Unix the user's own `$SHELL` wins.
pub fn shell_command(configured: Option<&str>) -> (String, Vec<String>) {
    if let Some(configured) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let mut parts = split_command(configured);
        let program = parts.remove(0);
        return (program, parts);
    }
    if cfg!(windows) {
        match std::env::var("COMSPEC") {
            Ok(comspec) => {
                let lower = comspec.to_ascii_lowercase();
                if lower.ends_with("cmd.exe") {
                    // cmd has no colour support and a poor line editor; prefer
                    // Windows PowerShell, which ships with every supported build.
                    ("powershell.exe".to_string(), vec!["-NoLogo".to_string()])
                } else {
                    (comspec, Vec::new())
                }
            }
            Err(_) => ("powershell.exe".to_string(), vec!["-NoLogo".to_string()]),
        }
    } else {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
        (shell, Vec::new())
    }
}

fn split_command(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in line.chars() {
        match (quote, character) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => quote = Some(character),
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            (None, c) => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    if parts.is_empty() {
        parts.push(if cfg!(windows) {
            "powershell.exe".to_string()
        } else {
            "/bin/sh".to_string()
        });
    }
    parts
}

/// One live shell session.
///
/// The reader thread feeds a VT100 parser that the UI reads under a short lock,
/// so rendering never waits on the child process.
pub struct Terminal {
    parser: Arc<Mutex<Parser>>,
    program: String,
    directory: PathBuf,
    size: Mutex<(u16, u16)>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Mutex<Box<dyn portable_pty::MasterPty + Send>>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    finished: Arc<AtomicBool>,
}

impl Terminal {
    /// Start the configured shell, or the platform default, in `directory`.
    pub fn start(
        configured_shell: Option<&str>,
        directory: &Path,
        cols: u16,
        rows: u16,
    ) -> Result<Self> {
        let (program, arguments) = shell_command(configured_shell);
        let size = (cols.max(20), rows.max(4));
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: size.1,
                cols: size.0,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| TerminalError::Pty(error.to_string()))?;

        let mut command = CommandBuilder::new(&program);
        for argument in &arguments {
            command.arg(argument);
        }
        command.cwd(directory);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("KILN_TERMINAL", "1");

        let child = pty
            .slave
            .spawn_command(command)
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        drop(pty.slave);

        let mut reader = pty
            .master
            .try_clone_reader()
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(
            pty.master
                .take_writer()
                .map_err(|error| TerminalError::Pty(error.to_string()))?,
        ));

        let parser = Arc::new(Mutex::new(Parser::new(size.1, size.0, SCROLLBACK)));
        let finished = Arc::new(AtomicBool::new(false));

        let feed = Arc::clone(&parser);
        let replies = Arc::clone(&writer);
        let done = Arc::clone(&finished);
        thread::Builder::new()
            .name("kiln-terminal-reader".into())
            .spawn(move || {
                let mut buffer = [0_u8; 8 * 1024];
                loop {
                    match reader.read(&mut buffer) {
                        Ok(0) => break,
                        Ok(read) => {
                            let chunk = &buffer[..read];
                            let cursor = {
                                let mut parser = feed.lock();
                                parser.process(chunk);
                                parser.screen().cursor_position()
                            };
                            // A pseudo terminal on Windows opens with a cursor
                            // position query; the shell blocks until it is
                            // answered, so reply before anything else happens.
                            let answer = crate::query::answer(chunk, cursor);
                            if !answer.is_empty() {
                                let mut writer = replies.lock();
                                if writer.write_all(&answer).is_err() {
                                    break;
                                }
                                let _ = writer.flush();
                            }
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                        Err(error) => {
                            debug!("terminal reader stopped: {error}");
                            break;
                        }
                    }
                }
                done.store(true, Ordering::Relaxed);
            })
            .map_err(TerminalError::Io)?;

        debug!("terminal started: {program} in {}", directory.display());
        Ok(Self {
            parser,
            program,
            directory: directory.to_path_buf(),
            size: Mutex::new(size),
            writer,
            master: Mutex::new(pty.master),
            child: Mutex::new(child),
            finished,
        })
    }

    /// Read the current screen under the parser lock.
    pub fn read<R>(&self, read: impl FnOnce(&Screen) -> R) -> R {
        read(self.parser.lock().screen())
    }

    /// Move the view by `lines`, positive towards older output, and return the
    /// new distance from the live screen. The parser clamps to what exists.
    pub fn scroll_by(&self, lines: isize) -> usize {
        let mut parser = self.parser.lock();
        let screen = parser.screen_mut();
        let next = screen.scrollback().saturating_add_signed(lines);
        screen.set_scrollback(next);
        screen.scrollback()
    }

    /// Return to the live screen.
    pub fn scroll_to_live(&self) {
        self.parser.lock().screen_mut().set_scrollback(0);
    }

    /// Send keystrokes, a paste, or an escape sequence to the shell.
    pub fn write(&self, bytes: &[u8]) -> Result<()> {
        if self.finished.load(Ordering::Relaxed) {
            return Err(TerminalError::Ended);
        }
        let mut writer = self.writer.lock();
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }

    /// Match the pseudo terminal and the screen model to a new cell grid.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        let cols = cols.max(20);
        let rows = rows.max(4);
        let mut current = self.size.lock();
        if (cols, rows) == *current {
            return Ok(());
        }
        self.master
            .lock()
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| TerminalError::Pty(error.to_string()))?;
        self.parser.lock().screen_mut().set_size(rows, cols);
        *current = (cols, rows);
        Ok(())
    }

    /// The grid the session was last sized to.
    pub fn size(&self) -> (u16, u16) {
        *self.size.lock()
    }

    /// The program that was launched, for display in the header.
    pub fn program(&self) -> &str {
        &self.program
    }

    /// The directory the shell was started in.
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// False once the child has exited or the pty has closed.
    pub fn running(&self) -> bool {
        if self.finished.load(Ordering::Relaxed) {
            return false;
        }
        matches!(self.child.lock().try_wait(), Ok(None))
    }

    /// Terminate the shell. Used when the project closes or Kiln exits.
    pub fn kill(&self) {
        if let Err(error) = self.child.lock().kill() {
            warn!("could not stop the terminal: {error}");
        }
        self.finished.store(true, Ordering::Relaxed);
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for_text(terminal: &Terminal, needle: &str) -> bool {
        for _ in 0..240 {
            if terminal.read(|screen| screen.contents().contains(needle)) {
                return true;
            }
            thread::sleep(std::time::Duration::from_millis(25));
        }
        false
    }

    #[test]
    fn an_interactive_shell_echoes_its_output() {
        let directory = tempfile::tempdir().unwrap();
        let terminal = Terminal::start(None, directory.path(), 80, 24).unwrap();
        // A shell that is still starting drops the write, and on a loaded
        // runner that is the difference between six seconds and none, so the
        // command is repeated while the budget lasts instead of written once.
        let mut screen = String::new();
        for _ in 0..4 {
            terminal.write(b"echo kiln-terminal-check\r").unwrap();
            if wait_for_text(&terminal, "kiln-terminal-check") {
                terminal.kill();
                return;
            }
            screen = terminal.read(|screen| screen.contents());
        }
        terminal.kill();
        panic!("the shell never echoed the command; screen was:\n{screen}");
    }

    #[test]
    fn a_configured_shell_is_split_into_a_program_and_arguments() {
        let (program, arguments) = shell_command(Some("bash --noprofile -i"));
        assert_eq!(program, "bash");
        assert_eq!(arguments, vec!["--noprofile", "-i"]);
    }

    #[test]
    fn quoted_arguments_survive_splitting() {
        let (program, arguments) =
            shell_command(Some("\"C:\\Program Files\\Git\\bin\\bash.exe\" -i"));
        assert_eq!(program, "C:\\Program Files\\Git\\bin\\bash.exe");
        assert_eq!(arguments, vec!["-i"]);
    }

    #[test]
    fn scrolling_reaches_lines_above_the_live_screen() {
        let directory = tempfile::tempdir().unwrap();
        let terminal = Terminal::start(None, directory.path(), 80, 5).unwrap();
        let history: String = (0..60).map(|line| format!("row-{line}\r\n")).collect();
        terminal.parser.lock().process(history.as_bytes());
        assert!(!terminal.read(|screen| screen.contents().contains("row-3\n")));
        // Further back than one screen: the parser used to panic here.
        let offset = terminal.scroll_by(isize::MAX);
        assert!(offset > 5, "only {offset} lines of history");
        assert!(terminal.read(|screen| screen.contents().contains("row-")));
        assert!(terminal.scroll_by(-3) < offset);
        terminal.scroll_to_live();
        assert_eq!(terminal.read(|screen| screen.scrollback()), 0);
        terminal.kill();
    }

    #[test]
    fn resize_changes_the_reported_grid() {
        let directory = tempfile::tempdir().unwrap();
        let terminal = Terminal::start(None, directory.path(), 80, 24).unwrap();
        terminal.resize(100, 30).unwrap();
        assert_eq!(terminal.size(), (100, 30));
        assert_eq!(terminal.read(|screen| screen.size()), (30, 100));
        terminal.resize(100, 30).unwrap();
        assert_eq!(terminal.read(|screen| screen.size()), (30, 100));
        terminal.kill();
    }
}
