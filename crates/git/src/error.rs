/// Failure reported by the Git backend.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// The repository could not be opened, read or queried.
    #[error("git: {0}")]
    Backend(String),
}

impl GitError {
    /// Wraps any backend error by its message so callers do not depend on the backend's types.
    pub(crate) fn backend(err: &impl std::fmt::Display) -> Self {
        Self::Backend(err.to_string())
    }
}
