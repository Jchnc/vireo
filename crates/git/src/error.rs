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
    /// A path that is not inside the working tree.
    #[error("path is outside the repository: {}", .0.display())]
    OutsideRepository(PathBuf),
    /// A file could not be removed or otherwise accessed on disk.
    #[error("io: {0}")]
    Io(String),
}

impl GitError {
    /// Wraps any backend error by its message so callers do not depend on the backend's types.
    pub(crate) fn backend(err: &impl std::fmt::Display) -> Self {
        Self::Backend(err.to_string())
    }
}
