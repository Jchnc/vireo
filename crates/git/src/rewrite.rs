//! Doing things at a commit of the history: checking it out, tagging it, applying or undoing
//! its change, and moving the current branch to it.

use std::path::PathBuf;

use crate::cli::{command_error, run, run_checked};
use crate::error::GitError;
use crate::repository::Repository;

/// How far `git reset` goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// Moves the branch only: the index and the files stay as they are.
    Soft,
    /// Moves the branch and empties the index, keeping the files: the changes become unstaged.
    Mixed,
    /// Moves the branch and puts the index and the files at the commit. Local changes are lost.
    Hard,
}

impl ResetMode {
    fn flag(self) -> &'static str {
        match self {
            Self::Soft => "--soft",
            Self::Mixed => "--mixed",
            Self::Hard => "--hard",
        }
    }
}

/// How applying or undoing a commit ended, when git did not refuse outright.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickOutcome {
    /// The change was made and committed.
    Done,
    /// The change met others in the same places. The files named hold conflict markers to
    /// resolve and commit, and the operation waits for that.
    Conflicts(Vec<PathBuf>),
}

impl Repository {
    /// Checks out the commit `id`, leaving `HEAD` detached.
    ///
    /// # Errors
    /// Fails when the commit does not exist or local changes would be overwritten.
    pub fn checkout_commit(&self, id: &str) -> Result<(), GitError> {
        let commit = commit_of(id)?;
        run_checked(
            self.workdir(),
            &["switch", "--detach", &commit],
            None,
            false,
        )
        .map(drop)
    }

    /// Creates the tag `name` at the commit `id`.
    ///
    /// # Errors
    /// [`GitError::InvalidTagName`] for a name git rejects, or git's own failure: the tag exists.
    pub fn create_tag(&self, name: &str, id: &str) -> Result<(), GitError> {
        let valid = !name.trim().is_empty()
            && !name.starts_with('-')
            && run(
                self.workdir(),
                &["check-ref-format", &format!("refs/tags/{name}")],
                None,
                true,
            )?
            .success;
        if !valid {
            return Err(GitError::InvalidTagName(name.to_owned()));
        }
        let commit = commit_of(id)?;
        run_checked(self.workdir(), &["tag", name, &commit], None, false).map(drop)
    }

    /// Applies the change of the commit `id` on top of `HEAD`, as a new commit. For a merge, the
    /// change is the one against its first parent.
    ///
    /// # Errors
    /// Git's own failure: local changes would be overwritten, the change is already in. Nothing
    /// is left half done then.
    pub fn cherry_pick(&self, id: &str) -> Result<PickOutcome, GitError> {
        self.pick("cherry-pick", id)
    }

    /// Commits the opposite of the change of the commit `id`.
    ///
    /// # Errors
    /// As [`Repository::cherry_pick`].
    pub fn revert_commit(&self, id: &str) -> Result<PickOutcome, GitError> {
        self.pick("revert", id)
    }

    /// Runs `git <verb> <id>`, which both commands share: conflicts leave the operation waiting,
    /// and any other failure is undone.
    fn pick(&self, verb: &str, id: &str) -> Result<PickOutcome, GitError> {
        let commit = commit_of(id)?;
        let before = self.unmerged();
        let mut args = vec![verb, "--no-edit"];
        if self.has_second_parent(id) {
            args.extend(["-m", "1"]);
        }
        args.push(&commit);
        let out = run(self.workdir(), &args, None, false)?;
        if out.success {
            return Ok(PickOutcome::Done);
        }
        let new: Vec<PathBuf> = self
            .unmerged()
            .into_iter()
            .filter(|path| !before.contains(path))
            .collect();
        if !new.is_empty() {
            return Ok(PickOutcome::Conflicts(new));
        }
        // A change that is empty on this branch leaves the operation waiting for a decision.
        let _ = run(self.workdir(), &[verb, "--abort"], None, false);
        Err(command_error(&args, &out))
    }

    fn has_second_parent(&self, id: &str) -> bool {
        run(
            self.workdir(),
            &["rev-parse", "--verify", "--quiet", &format!("{id}^2")],
            None,
            true,
        )
        .is_ok_and(|out| out.success)
    }

    /// Moves the current branch (or a detached `HEAD`) to the commit `id`.
    ///
    /// # Errors
    /// Fails when the commit does not exist or git refuses.
    pub fn reset_to(&self, id: &str, mode: ResetMode) -> Result<(), GitError> {
        let commit = commit_of(id)?;
        run_checked(
            self.workdir(),
            &["reset", mode.flag(), &commit],
            None,
            false,
        )
        .map(drop)
    }
}

/// The revision that names the commit `id` and nothing else, so that an id starting with a
/// dash never reaches git as an option.
fn commit_of(id: &str) -> Result<String, GitError> {
    if id.is_empty() || id.starts_with('-') {
        return Err(GitError::Backend(format!("'{id}' is not a commit")));
    }
    Ok(format!("{id}^{{commit}}"))
}
