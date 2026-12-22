//! Version control through the `git` program, so a project's own settings,
//! hooks and credentials work as they do everywhere else. Every call can take a
//! while; keep them off the interface thread.

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("git was not found. Install it from git-scm.com and restart Kiln.")]
    Missing,
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Io(std::io::Error),
}

pub type Result<T> = std::result::Result<T, GitError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Change {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflicted,
}

impl Change {
    fn of(letter: char) -> Option<Self> {
        match letter {
            '.' => None,
            'A' => Some(Self::Added),
            'D' => Some(Self::Deleted),
            'R' | 'C' => Some(Self::Renamed),
            _ => Some(Self::Modified),
        }
    }

    pub fn letter(self) -> &'static str {
        match self {
            Self::Added => "A",
            Self::Modified => "M",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Conflicted => "!",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Modified => "Modified",
            Self::Deleted => "Deleted",
            Self::Renamed => "Renamed",
            Self::Untracked => "New, not tracked",
            Self::Conflicted => "Conflict",
        }
    }
}

/// A file that differs, with its path from the top of the repository.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub path: String,
    /// The name it had before it was renamed.
    pub old_path: Option<String>,
    pub staged: Option<Change>,
    pub unstaged: Option<Change>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Status {
    /// `None` when a commit is checked out directly.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    /// Whether anything was ever committed.
    pub born: bool,
    pub entries: Vec<Entry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub author: String,
    pub when: String,
    pub subject: String,
    /// What points here, such as `HEAD -> main, origin/main`. Empty when only
    /// the commit itself is here.
    pub refs: String,
}

/// Which stored version of a file to read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Version {
    Head,
    Staged,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Repository {
    root: PathBuf,
}

impl Repository {
    /// The repository that holds `folder`, if it is in one.
    pub fn find(folder: &Path) -> Result<Option<Self>> {
        // `cdup` is relative, which keeps Windows path styles out of it.
        match run(folder, &["rev-parse", "--show-cdup"], None) {
            Ok(up) => {
                let up = String::from_utf8_lossy(&up);
                let mut root = folder.to_path_buf();
                for _ in up.matches("..") {
                    root.pop();
                }
                Ok(Some(Self { root }))
            }
            Err(GitError::Failed(text)) if text.contains("not a git repository") => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Start a repository, with a `.gitignore` for build output when there is
    /// none.
    pub fn create(folder: &Path) -> Result<Self> {
        run(folder, &["init"], None)?;
        let ignore = folder.join(".gitignore");
        if !ignore.exists() {
            std::fs::write(
                ignore,
                concat!(
                    ".kiln/\n.pio/\nbuild/\n",
                    "\n# Local credentials and device recordings\n",
                    ".env\n.env.*\n!.env.example\narduino_secrets.h\nkiln_secrets.h\n",
                    "*.key\n*.pem\n*.p12\n*.krec\n*.log\n",
                ),
            )
            .map_err(GitError::Io)?;
        }
        Ok(Self {
            root: folder.to_path_buf(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn git(&self, arguments: &[&str]) -> Result<String> {
        let output = run(&self.root, arguments, None)?;
        Ok(String::from_utf8_lossy(&output).into_owned())
    }

    pub fn status(&self) -> Result<Status> {
        let text = self.git(&[
            "status",
            "--porcelain=v2",
            "--branch",
            "--untracked-files=all",
            "-z",
        ])?;
        Ok(parse_status(&text))
    }

    /// A file as it was committed or staged. `None` when it did not exist.
    pub fn read(&self, version: Version, path: &str) -> Result<Option<String>> {
        let object = match version {
            Version::Head => format!("HEAD:{path}"),
            Version::Staged => format!(":{path}"),
        };
        if run(&self.root, &["cat-file", "-e", &object], None).is_err() {
            return Ok(None);
        }
        let bytes = run(&self.root, &["cat-file", "blob", &object], None)?;
        String::from_utf8(bytes)
            .map(Some)
            .map_err(|_| GitError::Failed(format!("{path} is not a text file.")))
    }

    pub fn stage(&self, paths: &[&str]) -> Result<()> {
        self.over("add", &["--all"], paths)
    }

    pub fn unstage(&self, paths: &[&str], born: bool) -> Result<()> {
        if born {
            self.over("restore", &["--staged"], paths)
        } else {
            self.over("rm", &["--cached", "--force"], paths)
        }
    }

    /// Throw away unstaged edits to tracked files. This cannot be undone.
    pub fn discard(&self, paths: &[&str]) -> Result<()> {
        self.over("restore", &["--worktree"], paths)
    }

    fn over(&self, command: &str, options: &[&str], paths: &[&str]) -> Result<()> {
        // Paths are names, never patterns: a file called `*` is just that file.
        let mut arguments = vec!["--literal-pathspecs", command];
        arguments.extend(options);
        arguments.push("--");
        for part in paths.chunks(100) {
            let mut arguments = arguments.clone();
            arguments.extend(part);
            run(&self.root, &arguments, None)?;
        }
        Ok(())
    }

    /// Commit what is staged.
    pub fn commit(&self, message: &str) -> Result<()> {
        run(&self.root, &["commit", "--file=-"], Some(message)).map(|_| ())
    }

    pub fn branches(&self) -> Result<Vec<String>> {
        let text = self.git(&["branch", "--format=%(refname:short)"])?;
        Ok(text
            .lines()
            .filter(|name| !name.starts_with('('))
            .map(str::to_owned)
            .collect())
    }

    pub fn switch(&self, branch: &str, create: bool) -> Result<()> {
        if branch.starts_with('-') {
            return Err(GitError::Failed(
                "A branch name cannot start with -.".into(),
            ));
        }
        let option: &[&str] = if create { &["--create"] } else { &[] };
        let mut arguments = vec!["switch"];
        arguments.extend(option);
        arguments.push(branch);
        self.git(&arguments).map(|_| ())
    }

    pub fn log(&self, limit: usize) -> Result<Vec<Commit>> {
        let limit = format!("--max-count={limit}");
        let text = self.git(&["log", &limit, "--format=%h%x1f%an%x1f%ar%x1f%s%x1f%d"])?;
        Ok(text
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(5, '\x1f').map(str::to_owned);
                Some(Commit {
                    hash: parts.next()?,
                    author: parts.next()?,
                    when: parts.next()?,
                    subject: parts.next()?,
                    // `%d` decorates as " (HEAD -> main)"; keep the inside.
                    refs: parts
                        .next()?
                        .trim()
                        .trim_start_matches('(')
                        .trim_end_matches(')')
                        .trim()
                        .to_owned(),
                })
            })
            .collect())
    }

    /// Send commits to the branch's remote, setting one up the first time.
    pub fn push(&self, branch: &str, has_upstream: bool) -> Result<()> {
        if has_upstream {
            return self.git(&["push"]).map(|_| ());
        }
        let remotes = self.git(&["remote"])?;
        let remote = remotes.lines().next().ok_or_else(|| {
            GitError::Failed(
                "This repository has no remote. Add one with `git remote add origin <address>`."
                    .into(),
            )
        })?;
        self.git(&["push", "--set-upstream", remote, branch])
            .map(|_| ())
    }

    /// Take new commits from the remote, only when that needs no merge.
    pub fn pull(&self) -> Result<()> {
        self.git(&["pull", "--ff-only"]).map(|_| ())
    }
}

fn run(folder: &Path, arguments: &[&str], input: Option<&str>) -> Result<Vec<u8>> {
    let mut command = Command::new("git");
    command
        // A repository from elsewhere must not start a program just because its
        // status was read.
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=false"])
        .args(arguments)
        .current_dir(folder)
        // There is no terminal to answer in. Credential helpers still work.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Inherited settings could point git at another repository.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        command.env_remove(name);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound if folder.is_dir() => GitError::Missing,
        _ => GitError::Io(error),
    })?;
    if let (Some(input), Some(mut pipe)) = (input, child.stdin.take()) {
        pipe.write_all(input.as_bytes()).map_err(GitError::Io)?;
    }
    let output = child.wait_with_output().map_err(GitError::Io)?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let text = [&output.stderr, &output.stdout]
        .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| "git stopped without saying why.".into());
    Err(GitError::Failed(
        text.trim_start_matches("fatal: ")
            .trim_start_matches("error: ")
            .to_owned(),
    ))
}

fn parse_status(text: &str) -> Status {
    let mut status = Status::default();
    let mut records = text.split('\0');
    while let Some(record) = records.next() {
        let (kind, rest) = record.split_once(' ').unwrap_or_default();
        match kind {
            "#" => match rest.split_once(' ') {
                Some(("branch.oid", id)) => status.born = id != "(initial)",
                Some(("branch.head", name)) if name != "(detached)" => {
                    status.branch = Some(name.to_owned());
                }
                Some(("branch.upstream", name)) => status.upstream = Some(name.to_owned()),
                Some(("branch.ab", counts)) => {
                    let mut counts = counts
                        .split(' ')
                        .map(|count| count.trim_start_matches(['+', '-']).parse().unwrap_or(0));
                    status.ahead = counts.next().unwrap_or(0);
                    status.behind = counts.next().unwrap_or(0);
                }
                _ => {}
            },
            "1" | "2" => {
                let fields = if kind == "1" { 8 } else { 9 };
                let mut parts = rest.splitn(fields, ' ');
                let letters = parts.next().unwrap_or_default();
                let Some(path) = parts.last() else { continue };
                let mut letters = letters.chars();
                status.entries.push(Entry {
                    path: path.to_owned(),
                    old_path: (kind == "2")
                        .then(|| records.next().map(str::to_owned))
                        .flatten(),
                    staged: letters.next().and_then(Change::of),
                    unstaged: letters.next().and_then(Change::of),
                });
            }
            "u" => {
                if let Some(path) = rest.splitn(10, ' ').last() {
                    status.entries.push(Entry {
                        path: path.to_owned(),
                        old_path: None,
                        staged: None,
                        unstaged: Some(Change::Conflicted),
                    });
                }
            }
            "?" => status.entries.push(Entry {
                path: rest.to_owned(),
                old_path: None,
                staged: None,
                unstaged: Some(Change::Untracked),
            }),
            _ => {}
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repository() -> (tempfile::TempDir, Repository) {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(Repository::find(folder.path()).unwrap(), None);
        let repository = Repository::create(folder.path()).unwrap();
        for setting in [
            ["config", "user.name", "Test"],
            ["config", "user.email", "test@example.invalid"],
            ["config", "core.autocrlf", "false"],
            ["config", "commit.gpgsign", "false"],
        ] {
            repository.git(&setting).unwrap();
        }
        repository.git(&["checkout", "-b", "main"]).unwrap();
        (folder, repository)
    }

    fn entry<'a>(status: &'a Status, path: &str) -> &'a Entry {
        status
            .entries
            .iter()
            .find(|entry| entry.path == path)
            .unwrap()
    }

    #[test]
    fn new_projects_hide_local_device_data_but_keep_templates() {
        let (folder, repo) = repository();
        for file in [
            ".env.local",
            ".env.example",
            "arduino_secrets.h",
            "kiln_secrets.h",
            "device.key",
            "board.krec",
            "serial.log",
            "Blink.ino",
        ] {
            std::fs::write(folder.path().join(file), "").unwrap();
        }
        let status = repo.status().unwrap();
        assert_eq!(status.entries.len(), 3, "{status:?}");
        for name in [".gitignore", ".env.example", "Blink.ino"] {
            assert_eq!(entry(&status, name).unstaged, Some(Change::Untracked));
        }
    }

    #[test]
    fn a_change_goes_from_edit_to_commit() {
        let (folder, repository) = repository();
        let file = folder.path().join("my sketch é.ino");
        let name = "my sketch é.ino";
        std::fs::write(&file, "one\n").unwrap();

        let status = repository.status().unwrap();
        assert!(!status.born);
        assert_eq!(entry(&status, name).unstaged, Some(Change::Untracked));

        repository.stage(&[name]).unwrap();
        repository.unstage(&[name], false).unwrap();
        repository.stage(&[name, ".gitignore"]).unwrap();
        assert_eq!(
            entry(&repository.status().unwrap(), name).staged,
            Some(Change::Added)
        );
        repository.commit("First \"sketch\"\n\n$(not run)").unwrap();
        let log = repository.log(10).unwrap();
        assert_eq!(
            (log.len(), log[0].subject.as_str()),
            (1, "First \"sketch\"")
        );

        std::fs::write(&file, "two\n").unwrap();
        repository.stage(&[name]).unwrap();
        std::fs::write(&file, "three\n").unwrap();
        let status = repository.status().unwrap();
        assert!(status.born && status.branch.as_deref() == Some("main"));
        let found = entry(&status, name);
        assert_eq!(
            (found.staged, found.unstaged),
            (Some(Change::Modified), Some(Change::Modified))
        );
        let read = |version| repository.read(version, name).unwrap().unwrap();
        assert_eq!(
            (read(Version::Head), read(Version::Staged)),
            ("one\n".into(), "two\n".into())
        );
        assert_eq!(repository.read(Version::Head, "none").unwrap(), None);

        repository.discard(&[name]).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two\n");
        repository.unstage(&[name], true).unwrap();
        assert_eq!(entry(&repository.status().unwrap(), name).staged, None);
    }

    #[test]
    fn branches_switch_and_a_folder_inside_finds_the_top() {
        let (folder, repository) = repository();
        repository.stage(&[".gitignore"]).unwrap();
        repository.commit("Start").unwrap();
        repository.switch("motor", true).unwrap();
        assert_eq!(repository.branches().unwrap(), ["main", "motor"]);
        repository.switch("main", false).unwrap();
        assert!(repository.switch("missing", false).is_err());
        assert!(repository.switch("--detach", false).is_err());
        assert!(repository.push("main", false).is_err());
        let inside = folder.path().join("a/b");
        std::fs::create_dir_all(&inside).unwrap();
        let found = Repository::find(&inside).unwrap().unwrap();
        assert_eq!(found.root(), folder.path());
    }

    #[test]
    fn commits_travel_through_a_remote() {
        let (_folder, repository) = repository();
        let remote = tempfile::tempdir().unwrap();
        run(remote.path(), &["init", "--bare"], None).unwrap();
        repository.stage(&[".gitignore"]).unwrap();
        repository.commit("Start").unwrap();
        let address = remote.path().to_str().unwrap();
        repository
            .git(&["remote", "add", "origin", address])
            .unwrap();
        repository.push("main", false).unwrap();
        let status = repository.status().unwrap();
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (0, 0));
        repository.pull().unwrap();
    }

    #[test]
    fn renames_and_conflicts_are_read() {
        let text = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
            2 R. N... 100644 100644 100644 aaa bbb R100 new name.h\0old name.h\0\
            u UU N... 100644 100644 100644 100644 a b c both.h\0";
        let status = parse_status(text);
        assert_eq!((status.ahead, status.behind), (2, 1));
        assert_eq!(status.entries[0].path, "new name.h");
        assert_eq!(status.entries[0].old_path.as_deref(), Some("old name.h"));
        assert_eq!(status.entries[0].staged, Some(Change::Renamed));
        assert_eq!(status.entries[1].unstaged, Some(Change::Conflicted));
        assert_eq!(status.entries[1].path, "both.h");
    }
}
