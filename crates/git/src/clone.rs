//! Cloning a repository, with the progress git reports and a way to stop.
//!
//! Like every network command it runs without a terminal, so credentials come from the user's
//! credential helper or agent; a missing one is reported instead of waiting for input.

use std::io::{BufReader, Read};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::cli::{self, Output};
use crate::error::GitError;
use crate::sync::network_error;

/// How often a clone looks at the stop request while git is quiet.
const POLL: Duration = Duration::from_millis(100);

/// Where a clone is, as git reports it: a stage such as `Receiving objects` and how far along it
/// is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloneProgress {
    /// What git is doing now.
    pub stage: String,
    /// How much of the stage is done, from 0 to 100; `None` while git only counts.
    pub percent: Option<u8>,
}

impl CloneProgress {
    /// Reads one line of git's progress output, such as `Receiving objects:  45% (45/100)`.
    /// Lines that are not progress, such as `Cloning into 'x'...`, give `None`.
    #[must_use]
    pub fn parse(line: &str) -> Option<Self> {
        let line = line.trim();
        let line = line.strip_prefix("remote: ").unwrap_or(line);
        let (stage, rest) = line.split_once(':')?;
        if stage.is_empty() || !stage.starts_with(|c: char| c.is_ascii_uppercase()) {
            return None;
        }
        let rest = rest.trim_start();
        let percent = rest
            .split_once('%')
            .and_then(|(digits, _)| digits.trim().parse::<u8>().ok())
            .map(|percent| percent.min(100));
        // A progress line is a number with a percentage or a bare count.
        if percent.is_none() && !rest.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            stage: stage.to_owned(),
            percent,
        })
    }
}

/// The folder name git would choose for cloning `url`: its last path segment without `.git`.
/// `None` when the address has no such segment.
#[must_use]
pub fn repository_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let url = url.strip_suffix(".git").unwrap_or(url);
    let name = url.rsplit(['/', '\\', ':']).next()?;
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['<', '>', '"', '|', '?', '*']);
    valid.then(|| name.to_owned())
}

/// Clones `url` into the new folder `destination`, whose parent must exist.
///
/// `on_progress` hears what git reports while it works, and a `true` in `cancel` stops the clone
/// and removes what it created.
///
/// # Errors
/// [`GitError::AuthenticationFailed`] when the remote wants credentials git does not have,
/// [`GitError::Cancelled`] when `cancel` stopped it, [`GitError::GitNotFound`] without git, or
/// git's own failure (unreachable host, unknown repository, ...).
pub fn clone(
    url: &str,
    destination: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(&CloneProgress),
) -> Result<(), GitError> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = destination.file_name().ok_or_else(|| {
        GitError::Backend(format!("'{}' is not a folder name", destination.display()))
    })?;
    // A folder that was there before is not git's to remove when the clone is stopped.
    let existed = destination.exists();
    let args = ["clone", "--progress", "--", url];
    let mut child = cli::command(parent, false)
        .args(args)
        .arg(name)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| cli::spawn_error(&err))?;
    let stderr = child.stderr.take();
    let (lines, heard) = mpsc::channel();
    // Git ends its progress lines with a carriage return, so it is read in pieces off this thread.
    let reader = thread::spawn(move || {
        let mut text = Vec::new();
        let mut pending = Vec::new();
        let bytes = stderr
            .into_iter()
            .flat_map(|pipe| BufReader::new(pipe).bytes());
        for byte in bytes.map_while(Result::ok) {
            text.push(byte);
            if byte == b'\r' || byte == b'\n' {
                let _ = lines.send(String::from_utf8_lossy(&pending).into_owned());
                pending.clear();
            } else {
                pending.push(byte);
            }
        }
        if !pending.is_empty() {
            let _ = lines.send(String::from_utf8_lossy(&pending).into_owned());
        }
        text
    });
    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            if !existed {
                let _ = std::fs::remove_dir_all(destination);
            }
            return Err(GitError::Cancelled);
        }
        match heard.recv_timeout(POLL) {
            Ok(line) => {
                if let Some(progress) = CloneProgress::parse(&line) {
                    on_progress(&progress);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break child.wait().map_err(|err| GitError::Io(err.to_string()))?;
            }
        }
    };
    let stderr = reader.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let out = Output {
        stdout: Vec::new(),
        stderr,
        success: false,
        code: status.code(),
    };
    Err(network_error(&args, &out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::Sandbox;

    #[test]
    fn progress_lines_are_read() {
        let received = CloneProgress::parse("Receiving objects:  45% (45/100), 1.2 MiB | 3 MiB/s");
        assert_eq!(
            received,
            Some(CloneProgress {
                stage: "Receiving objects".into(),
                percent: Some(45),
            })
        );
        let remote = CloneProgress::parse("remote: Compressing objects: 100% (12/12), done.");
        assert_eq!(remote.map(|p| p.percent), Some(Some(100)));
        let counting = CloneProgress::parse("remote: Enumerating objects: 328, done.");
        assert_eq!(
            counting,
            Some(CloneProgress {
                stage: "Enumerating objects".into(),
                percent: None,
            })
        );
    }

    #[test]
    fn other_lines_are_not_progress() {
        assert_eq!(CloneProgress::parse("Cloning into 'vireo'..."), None);
        assert_eq!(CloneProgress::parse("fatal: repository not found"), None);
        assert_eq!(CloneProgress::parse(""), None);
    }

    #[test]
    fn the_folder_is_named_after_the_repository() {
        for (url, name) in [
            ("https://github.com/owner/vireo.git", "vireo"),
            ("https://github.com/owner/vireo/", "vireo"),
            ("git@github.com:owner/vireo.git", "vireo"),
            ("  ssh://git@host/a/b.c.git  ", "b.c"),
            ("C:\\repos\\vireo", "vireo"),
            ("vireo", "vireo"),
        ] {
            assert_eq!(repository_name(url).as_deref(), Some(name), "{url}");
        }
        assert_eq!(repository_name(""), None);
        assert_eq!(repository_name("https://host/.."), None);
        assert_eq!(repository_name(".git"), None);
    }

    #[test]
    fn a_repository_is_cloned_with_its_files() {
        let Some(sandbox) = Sandbox::with_remote() else {
            return;
        };
        sandbox.commit_files(&[("README.md", "hello\n")]);
        sandbox.git(&["push", "-q", "origin", "HEAD:trunk"]);
        let target = sandbox.remote_dir().with_file_name("copy");
        clone(
            &sandbox.remote_dir().to_string_lossy(),
            &target,
            &AtomicBool::new(false),
            |_| {},
        )
        .expect("cloned");
        assert_eq!(
            std::fs::read_to_string(target.join("README.md")).expect("file"),
            "hello\n"
        );
    }

    #[test]
    fn a_missing_repository_is_an_error() {
        let Some(sandbox) = Sandbox::new(false) else {
            return;
        };
        let target = sandbox.remote_dir().with_file_name("nothing");
        let missing = sandbox.remote_dir().with_file_name("absent.git");
        let result = clone(
            &missing.to_string_lossy(),
            &target,
            &AtomicBool::new(false),
            |_| {},
        );
        assert!(
            matches!(result, Err(GitError::Command { .. })),
            "{result:?}"
        );
        assert!(!target.exists());
    }

    #[test]
    fn a_stopped_clone_leaves_nothing_behind() {
        let Some(sandbox) = Sandbox::with_remote() else {
            return;
        };
        sandbox.commit_files(&[("a.txt", "a\n")]);
        sandbox.git(&["push", "-q", "origin", "HEAD:trunk"]);
        let target = sandbox.remote_dir().with_file_name("stopped");
        let result = clone(
            &sandbox.remote_dir().to_string_lossy(),
            &target,
            &AtomicBool::new(true),
            |_| {},
        );
        assert!(matches!(result, Err(GitError::Cancelled)), "{result:?}");
        assert!(!target.exists());
    }
}
