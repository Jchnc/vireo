use std::path::PathBuf;

/// Failure reported by the Git backend.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The repository could not be opened, read or queried.
    #[error("git: {0}")]
    Backend(String),
    /// The `git` executable is not on `PATH`.
    #[error("git executable not found")]
    GitNotFound,
    /// A `git` command exited with an error.
    #[error("git {args}: {message}")]
    Command {
        /// The arguments of the failed command, paths elided.
        args: String,
        /// What git said, trimmed.
        message: String,
    },
    /// A commit message that is empty or only whitespace.
    #[error("commit message is empty")]
    EmptyMessage,
    /// A commit was requested while nothing is staged. Carries git's own line.
    #[error("{0}")]
    NothingToCommit(String),
    /// `user.name` or `user.email` is not configured. Carries git's own explanation.
    #[error("{0}")]
    IdentityMissing(String),
    /// A stash was requested while there are no changes to put in it.
    #[error("there are no local changes to stash")]
    NothingToStash,
    /// A stash that is not in the list any more: it was dropped or applied elsewhere.
    #[error("that stash no longer exists")]
    StashGone,
    /// A branch name git does not accept.
    #[error("'{0}' is not a valid branch name")]
    InvalidBranchName(String),
    /// A tag name git does not accept.
    #[error("'{0}' is not a valid tag name")]
    InvalidTagName(String),
    /// A network operation was refused for lack of valid credentials. Carries git's own text.
    #[error("{0}")]
    AuthenticationFailed(String),
    /// The user stopped a long operation, such as a clone.
    #[error("cancelled")]
    Cancelled,
    /// A pull or push needs a remote, and the repository has none.
    #[error("this repository has no remote")]
    NoRemote,
    /// A push or pull needs an upstream branch, and the current branch has none.
    #[error("branch '{0}' has no upstream branch")]
    NoUpstream(String),
    /// An operation needs a branch, but `HEAD` is detached.
    #[error("HEAD is detached; switch to a branch first")]
    DetachedHead,
    /// A pull stopped on merge conflicts, which are left in the working tree.
    #[error("{0}")]
    MergeConflict(String),
    /// A path that is not inside the working tree.
    #[error("path is outside the repository: {}", .0.display())]
    OutsideRepository(PathBuf),
    /// A command that would let a folder that is not trusted run a program was not started.
    #[error("{0}")]
    Untrusted(String),
    /// A file could not be removed or otherwise accessed on disk.
    #[error("io: {0}")]
    Io(String),
}

impl GitError {
    /// What to tell the user: git's own words for a failed command, without the command line.
    #[must_use]
    pub fn detail(&self) -> String {
        match self {
            Self::Command { message, .. } => tidy(message),
            other => other.to_string(),
        }
    }

    /// Wraps any backend error by its message so callers do not depend on the backend's types.
    pub(crate) fn backend(err: &impl std::fmt::Display) -> Self {
        Self::Backend(err.to_string())
    }
}

/// git's output without the `error:` and `fatal:` labels and the `hint:` lines, which advise on
/// command line use.
fn tidy(message: &str) -> String {
    message
        .lines()
        .filter(|line| !line.starts_with("hint:"))
        .map(|line| {
            line.strip_prefix("error: ")
                .or_else(|| line.strip_prefix("fatal: "))
                .unwrap_or(line)
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_drop_labels_and_hints() {
        let err = GitError::Command {
            args: "switch main".into(),
            message: "error: Your local changes would be overwritten by checkout:\n\ta.txt\n\
                      hint: stash them\nAborting"
                .into(),
        };
        assert_eq!(
            err.detail(),
            "Your local changes would be overwritten by checkout:\n\ta.txt\nAborting"
        );
        assert_eq!(GitError::NoRemote.detail(), "this repository has no remote");
    }
}
