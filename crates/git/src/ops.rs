//! Index, commit and history operations, all through the `git` executable.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use crate::changes::FileChange;
use crate::cli::{self, chunks, run, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// The commit `HEAD` points at, as much of it as a summary shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadCommit {
    /// The abbreviated object id.
    pub id: String,
    /// The first line of the message.
    pub subject: String,
    /// When it was committed, in seconds since the Unix epoch.
    pub time: i64,
}

impl Repository {
    /// Stages `paths` (files or folders, absolute or relative to the working tree), including
    /// deletions.
    ///
    /// # Errors
    /// Fails when a path lies outside the working tree or git refuses it.
    pub fn stage(&self, paths: &[PathBuf]) -> Result<(), GitError> {
        self.run_on_paths(&["add"], paths)
    }

    /// Removes `paths` from the index, keeping the files on disk. A renamed file needs both the
    /// old and the new path to be fully unstaged.
    ///
    /// # Errors
    /// Fails when a path lies outside the working tree or git refuses it.
    pub fn unstage(&self, paths: &[PathBuf]) -> Result<(), GitError> {
        if self.has_head() {
            self.run_on_paths(&["restore", "--staged"], paths)
        } else {
            // `restore --staged` needs a HEAD to restore from.
            self.run_on_paths(&["reset", "-q"], paths)
        }
    }

    /// Stages every change, new files included. Ignored files stay out.
    ///
    /// # Errors
    /// Fails when git refuses.
    pub fn stage_all(&self) -> Result<(), GitError> {
        run_checked(self.target(), &["add", "-A"], None, false).map(drop)
    }

    /// Empties the index back to `HEAD`, keeping the files on disk.
    ///
    /// # Errors
    /// Fails when git refuses.
    pub fn unstage_all(&self) -> Result<(), GitError> {
        // A mixed reset also works before the first commit, unlike `restore --staged`.
        run_checked(self.target(), &["reset", "-q"], None, false).map(drop)
    }

    /// Throws away unstaged changes under `paths`: tracked files are restored from the index and
    /// untracked files are deleted from disk, which cannot be undone. Ignored files are never
    /// touched, nor are staged changes or conflicted files.
    ///
    /// # Errors
    /// Fails when a path lies outside the working tree, a file cannot be deleted or git refuses.
    pub fn discard(&self, paths: &[PathBuf]) -> Result<(), GitError> {
        let wanted = paths
            .iter()
            .map(|p| {
                self.relative(p)
                    .ok_or_else(|| GitError::OutsideRepository(p.clone()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Acting on what status reports keeps untracked and ignored files apart without guessing.
        let (mut restore, mut untracked) = (Vec::new(), Vec::new());
        for change in self.changes()?.unstaged {
            let Ok(rela) = change.path.strip_prefix(self.workdir()) else {
                continue;
            };
            if !wanted.iter().any(|w| rela.starts_with(w)) {
                continue;
            }
            let list = if change.kind == FileChange::Untracked {
                &mut untracked
            } else {
                &mut restore
            };
            list.push(pathspec(rela, &change.path)?);
        }
        // Git deletes the untracked files, so that the same holds on another machine.
        for (head, specs) in [
            (["restore", "--worktree", "--"], &restore),
            (["clean", "--force", "--"], &untracked),
        ] {
            for group in chunks(specs) {
                let mut args: Vec<OsString> = head.iter().map(OsString::from).collect();
                args.extend(group.iter().cloned());
                run_checked(self.target(), &args, None, false)?;
            }
        }
        Ok(())
    }

    /// Commits the index with `message`, or rewrites `HEAD` when `amend` is set. Returns the
    /// abbreviated id of the new commit.
    ///
    /// The message travels on stdin, so any text works. Hooks run as usual.
    ///
    /// # Errors
    /// [`GitError::EmptyMessage`] for a blank message, [`GitError::NothingToCommit`] when nothing
    /// is staged, [`GitError::IdentityMissing`] when `user.name` or `user.email` is unset, or the
    /// failure git reported (a hook, a lock, ...).
    pub fn commit(&self, message: &str, amend: bool) -> Result<String, GitError> {
        if message.trim().is_empty() {
            return Err(GitError::EmptyMessage);
        }
        let mut args = vec!["commit", "-F", "-"];
        if amend {
            args.push("--amend");
        }
        let out = run(self.target(), &args, Some(message.as_bytes()), false)?;
        if !out.success {
            return Err(self.explain_commit_failure(&args, &out));
        }
        let id = run_checked(self.target(), &["rev-parse", "--short", "HEAD"], None, true)?;
        Ok(id.stdout_text())
    }

    /// Tells the reasons `git commit` fails apart, using git's own words for each.
    fn explain_commit_failure(&self, args: &[&str], out: &cli::Output) -> GitError {
        for var in ["GIT_COMMITTER_IDENT", "GIT_AUTHOR_IDENT"] {
            if let Ok(ident) = run(self.target(), &["var", var], None, true)
                && !ident.success
            {
                return GitError::IdentityMissing(
                    String::from_utf8_lossy(&ident.stderr).trim().to_owned(),
                );
            }
        }
        // "nothing to commit" is printed on stdout with a bare exit code 1. A failing hook can look
        // the same, hence the check that the index really equals HEAD.
        if out.stderr.iter().all(u8::is_ascii_whitespace)
            && out.code == Some(1)
            && run(self.target(), &["diff", "--cached", "--quiet"], None, true)
                .is_ok_and(|d| d.success)
        {
            let text = out.stdout_text();
            let line = text.lines().rev().find(|l| !l.trim().is_empty());
            return GitError::NothingToCommit(
                line.unwrap_or("nothing to commit").trim().to_owned(),
            );
        }
        cli::command_error(args, out)
    }

    /// Content of `path` in the index (what is staged), with CRLF turned into `\n` like
    /// [`Repository::head_text`]. `None` when the index has no such file, or it is binary or not
    /// valid UTF-8.
    ///
    /// # Errors
    /// Fails when the path lies outside the working tree or git cannot run.
    pub fn index_text(&self, path: &Path) -> Result<Option<String>, GitError> {
        let mut object = OsString::from(":");
        object.push(self.pathspec_of(path)?);
        self.object_text(object)
    }

    /// The text an editor's gutter compares `path` with: its text in `HEAD` or, for a file that
    /// `git mv` or a staged rename gave a new name, the text it had under the old one, which `HEAD`
    /// does not have under the new. `None` for a file that is new to the repository.
    ///
    /// A staged file `HEAD` lacks is not compared with its staged text instead, as that would
    /// hide a new file's lines, which are all additions.
    ///
    /// # Errors
    /// Fails when `HEAD` or its objects cannot be read.
    pub fn base_text(&self, path: &Path) -> Result<Option<String>, GitError> {
        if let Some(text) = self.head_text(path)? {
            return Ok(Some(text));
        }
        // Only a staged file can have been renamed, and an untracked one is the common case.
        if self.index_text(path).ok().flatten().is_none() {
            return Ok(None);
        }
        let Some(rela) = self.relative(path) else {
            return Ok(None);
        };
        let renamed_from = self.changes()?.staged.into_iter().find_map(|change| {
            let FileChange::Renamed { from } = change.kind else {
                return None;
            };
            (self.relative(&change.path)? == rela).then_some(from)
        });
        renamed_from.map_or(Ok(None), |from| self.head_text(&from))
    }

    /// `path` as a `/`-separated path relative to the working tree.
    pub(crate) fn pathspec_of(&self, path: &Path) -> Result<String, GitError> {
        let rela = self
            .relative(path)
            .ok_or_else(|| GitError::OutsideRepository(path.to_path_buf()))?;
        Ok(pathspec(&rela, path)?.to_string_lossy().into_owned())
    }

    /// Text of the object `git show` names with `object`, CRLF turned into `\n`. `None` when it
    /// does not exist, or is binary or not valid UTF-8.
    pub(crate) fn object_text(&self, object: OsString) -> Result<Option<String>, GitError> {
        Ok(self.object_raw(object)?.map(|text| {
            if text.contains('\r') {
                text.replace("\r\n", "\n")
            } else {
                text
            }
        }))
    }

    /// Like [`Repository::object_text`], keeping the line endings the object has.
    pub(crate) fn object_raw(&self, object: OsString) -> Result<Option<String>, GitError> {
        let out = run(self.target(), &[OsString::from("show"), object], None, true)?;
        if !out.success {
            return Ok(None);
        }
        let Ok(text) = String::from_utf8(out.stdout) else {
            return Ok(None);
        };
        Ok((!text.contains('\0')).then_some(text))
    }

    /// Full message of `HEAD`, for pre-filling an amend. `None` before the first commit.
    #[must_use]
    pub fn last_commit_message(&self) -> Option<String> {
        let out = run(self.target(), &["log", "-1", "--format=%B"], None, true).ok()?;
        let text = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
        (out.success && !text.is_empty()).then_some(text)
    }

    /// The abbreviated id, subject line and commit time of `HEAD`. `None` before the first commit.
    #[must_use]
    pub fn head_commit(&self) -> Option<HeadCommit> {
        let out = run(
            self.target(),
            &["log", "-1", "--format=%h%x09%ct%x09%s"],
            None,
            true,
        )
        .ok()?;
        if !out.success {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut fields = text.trim_end().splitn(3, '\t');
        let id = fields.next()?.to_owned();
        let time = fields.next()?.parse().ok()?;
        let subject = fields.next()?.to_owned();
        Some(HeadCommit { id, subject, time })
    }

    /// Unified diff of `path`, between the index and the disk, or between `HEAD` and the index when
    /// `staged`. Empty for unchanged and untracked files.
    ///
    /// # Errors
    /// Fails when the path lies outside the working tree or git refuses.
    pub fn diff(&self, path: &Path, staged: bool) -> Result<String, GitError> {
        let rela = self
            .relative(path)
            .ok_or_else(|| GitError::OutsideRepository(path.to_path_buf()))?;
        let mut args: Vec<OsString> = vec!["diff".into()];
        if staged {
            args.push("--cached".into());
        }
        args.extend(["--no-color", "--no-ext-diff", "--no-textconv", "--"].map(OsString::from));
        args.push(pathspec(&rela, path)?);
        let out = run_checked(self.target(), &args, None, true)?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub(crate) fn has_head(&self) -> bool {
        run(
            self.target(),
            &["rev-parse", "--verify", "--quiet", "HEAD"],
            None,
            true,
        )
        .is_ok_and(|o| o.success)
    }

    /// Runs `git <head> -- <paths>`, splitting long path lists across several invocations.
    fn run_on_paths(&self, head: &[&str], paths: &[PathBuf]) -> Result<(), GitError> {
        let specs = paths
            .iter()
            .map(|p| {
                let rela = self
                    .relative(p)
                    .ok_or_else(|| GitError::OutsideRepository(p.clone()))?;
                pathspec(&rela, p)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for group in chunks(&specs) {
            let mut args: Vec<OsString> = head.iter().map(OsString::from).collect();
            args.push("--".into());
            args.extend(group.iter().cloned());
            run_checked(self.target(), &args, None, false)?;
        }
        Ok(())
    }
}

/// `rela` as a `/`-separated pathspec. `original` only labels the error.
fn pathspec(rela: &Path, original: &Path) -> Result<OsString, GitError> {
    let mut spec = OsString::new();
    for component in rela.components() {
        match component {
            Component::Normal(name) => {
                if !spec.is_empty() {
                    spec.push("/");
                }
                spec.push(name);
            }
            Component::CurDir => {}
            // `..` or a root would leave the working tree; the working tree itself is `stage_all`.
            _ => return Err(GitError::OutsideRepository(original.to_path_buf())),
        }
    }
    if spec.is_empty() {
        return Err(GitError::OutsideRepository(original.to_path_buf()));
    }
    Ok(spec)
}
