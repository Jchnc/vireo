//! Talking to remotes: fetch, pull, push and publishing a branch.
//!
//! Every command runs without a terminal (`GIT_TERMINAL_PROMPT=0`), so credentials come from the
//! user's credential helper or agent, and a missing one is reported instead of waiting for input.

use crate::cli::{self, Output, not_an_option, run};
use crate::error::GitError;
use crate::repository::Repository;

/// How the current branch relates to its remote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncStatus {
    /// The branch `HEAD` is on; `None` when detached or unborn.
    pub branch: Option<String>,
    /// Short name of the branch it tracks, such as `origin/main`; `None` before it is published.
    pub upstream: Option<String>,
    /// Commits not yet pushed. Zero until the upstream has been fetched once.
    pub ahead: usize,
    /// Commits not yet pulled. Zero until the upstream has been fetched once.
    pub behind: usize,
    /// Whether the repository has any remote.
    pub has_remote: bool,
}

/// Phrases git uses when a remote refuses the credentials it was given or has none to give.
const AUTH_FAILURES: &[&str] = &[
    "authentication failed",
    "could not read username",
    "could not read password",
    "terminal prompts disabled",
    "permission denied (publickey",
    "invalid credentials",
    "support for password authentication was removed",
    "the requested url returned error: 401",
    "the requested url returned error: 403",
    "access denied",
];

impl Repository {
    /// Names of the configured remotes. A name that starts with `-` is left out: git would read
    /// it as an option, and a repository can write one in its configuration.
    #[must_use]
    pub fn remotes(&self) -> Vec<String> {
        let names: Vec<String> = match self.local() {
            Some(inner) => inner
                .remote_names()
                .iter()
                .map(ToString::to_string)
                .collect(),
            None => self.remote_remotes(),
        };
        names
            .into_iter()
            .filter(|name| not_an_option(name).is_ok())
            .collect()
    }

    /// The branch the current one tracks, as `origin/main`, whether or not it was fetched yet.
    #[must_use]
    pub fn upstream(&self) -> Option<String> {
        if self.is_remote() {
            return self.remote_upstream();
        }
        self.tracking_ref().map(|name| name.shorten().to_string())
    }

    /// The branch, its upstream and how far they have drifted apart.
    #[must_use]
    pub fn sync_status(&self) -> SyncStatus {
        let (ahead, behind) = self.ahead_behind().unwrap_or_default();
        SyncStatus {
            branch: self.branch().filter(|_| !self.is_detached()),
            upstream: self.upstream(),
            ahead,
            behind,
            has_remote: !self.remotes().is_empty(),
        }
    }

    /// Downloads new commits from the current branch's remote (or `origin`) without touching the
    /// working tree.
    ///
    /// # Errors
    /// [`GitError::NoRemote`] without a remote, [`GitError::AuthenticationFailed`] when the remote
    /// wants credentials git does not have, or git's own failure (unreachable host, ...).
    pub fn fetch(&self) -> Result<(), GitError> {
        let remote = self.preferred_remote().ok_or(GitError::NoRemote)?;
        self.network(&["fetch", &remote])
    }

    /// Fetches, then merges (or rebases, as `pull.rebase` says) the upstream into the current
    /// branch. A history that diverged is merged when git has no preference configured.
    ///
    /// # Errors
    /// [`GitError::DetachedHead`], [`GitError::NoUpstream`], [`GitError::MergeConflict`] when the
    /// merge stopped on conflicts, plus the errors of [`Repository::fetch`].
    pub fn pull(&self) -> Result<(), GitError> {
        self.require_upstream()?;
        match self.network(&["pull", "--no-edit"]) {
            Err(GitError::Command { message, .. }) if needs_strategy(&message) => {
                self.network(&["pull", "--no-edit", "--no-rebase"])
            }
            result => result,
        }
    }

    /// Pushes the current branch to its upstream.
    ///
    /// # Errors
    /// [`GitError::NoUpstream`] for a branch that was never published (see
    /// [`Repository::publish`]), plus the errors of [`Repository::fetch`]; a push the remote
    /// rejects for lack of a pull first comes back as git's message.
    pub fn push(&self) -> Result<(), GitError> {
        self.require_upstream()?;
        self.network(&["push"])
    }

    /// Pushes the current branch to a remote, creating it there and making it the upstream.
    /// Returns the remote's name: the branch's own, else `origin`, else the first one.
    ///
    /// # Errors
    /// [`GitError::DetachedHead`], [`GitError::NoRemote`], plus the errors of
    /// [`Repository::fetch`].
    pub fn publish(&self) -> Result<String, GitError> {
        let branch = self.branch().filter(|_| !self.is_detached());
        let branch = not_an_option(&branch.ok_or(GitError::DetachedHead)?)?.to_owned();
        let remote = self.preferred_remote().ok_or(GitError::NoRemote)?;
        self.network(&["push", "--set-upstream", &remote, &branch])?;
        Ok(remote)
    }

    /// Pulls, then pushes what is left to push.
    ///
    /// # Errors
    /// Those of [`Repository::pull`] and [`Repository::push`].
    pub fn sync(&self) -> Result<(), GitError> {
        self.pull()?;
        if self.ahead_behind().is_some_and(|(ahead, _)| ahead > 0) {
            self.push()?;
        }
        Ok(())
    }

    /// The remote of the current branch's upstream, else `origin`, else the first one.
    fn preferred_remote(&self) -> Option<String> {
        let remotes = self.remotes();
        let upstream = self.upstream();
        upstream
            .as_deref()
            .and_then(|upstream| {
                remotes.iter().find(|remote| {
                    upstream
                        .strip_prefix(remote.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
                })
            })
            .or_else(|| remotes.iter().find(|remote| *remote == "origin"))
            .or(remotes.first())
            .cloned()
    }

    fn require_remote(&self) -> Result<(), GitError> {
        if self.remotes().is_empty() {
            return Err(GitError::NoRemote);
        }
        Ok(())
    }

    fn require_upstream(&self) -> Result<(), GitError> {
        self.require_remote()?;
        let branch = self.branch().filter(|_| !self.is_detached());
        let branch = branch.ok_or(GitError::DetachedHead)?;
        if self.upstream().is_none() {
            return Err(GitError::NoUpstream(branch));
        }
        Ok(())
    }

    /// Runs a command that reaches the network, telling credential failures and merge conflicts
    /// from other failures.
    fn network(&self, args: &[&str]) -> Result<(), GitError> {
        let out = run(self.target(), args, None, false)?;
        if out.success {
            Ok(())
        } else {
            Err(network_error(args, &out))
        }
    }
}

/// The error for a failed network command.
pub(crate) fn network_error(args: &[&str], out: &Output) -> GitError {
    let error = cli::command_error(args, out);
    let text = String::from_utf8_lossy(&out.stderr).to_lowercase();
    if AUTH_FAILURES.iter().any(|phrase| text.contains(phrase)) {
        return GitError::AuthenticationFailed(error.detail());
    }
    let everything = format!(
        "{text}\n{}",
        String::from_utf8_lossy(&out.stdout).to_lowercase()
    );
    let stopped = everything.contains("conflict") && everything.contains("fix conflicts");
    if stopped || everything.contains("could not apply") {
        return GitError::MergeConflict(
            "The merge stopped on conflicts. Resolve them in Source Control, then commit."
                .to_owned(),
        );
    }
    error
}

/// Whether a failed pull asks to choose between merging and rebasing.
fn needs_strategy(message: &str) -> bool {
    message.contains("divergent branches") || message.contains("reconcile")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(stderr: &str, stdout: &str) -> Output {
        Output {
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            success: false,
            code: Some(1),
        }
    }

    #[test]
    fn credential_failures_are_recognised() {
        for stderr in [
            "remote: Invalid username or password.\nfatal: Authentication failed for 'https://example.com/a.git/'",
            "fatal: could not read Username for 'https://example.com': terminal prompts disabled",
            "git@example.com: Permission denied (publickey).\nfatal: Could not read from remote repository.",
            "fatal: unable to access 'https://example.com/a.git/': The requested URL returned error: 403",
        ] {
            let err = network_error(&["push"], &failure(stderr, ""));
            assert!(matches!(err, GitError::AuthenticationFailed(_)), "{stderr}");
        }
    }

    #[test]
    fn other_failures_keep_gits_message() {
        let stderr = "fatal: unable to access 'https://nowhere.invalid/': Could not resolve host: nowhere.invalid";
        match network_error(&["fetch"], &failure(stderr, "")) {
            GitError::Command { message, .. } => assert!(message.contains("resolve host")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn merge_conflicts_are_recognised() {
        let stdout = "Auto-merging a.txt\nCONFLICT (content): Merge conflict in a.txt\nAutomatic merge failed; fix conflicts and then commit the result.\n";
        let err = network_error(&["pull"], &failure("", stdout));
        assert!(matches!(err, GitError::MergeConflict(_)), "{err:?}");
    }

    #[test]
    fn a_strategy_request_is_recognised() {
        assert!(needs_strategy(
            "hint: You have divergent branches and need to specify how to reconcile them.\nfatal: Need to specify how to reconcile divergent branches."
        ));
        assert!(!needs_strategy(
            "fatal: Not possible to fast-forward, aborting."
        ));
    }
}
