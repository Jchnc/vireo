use std::fmt;
use std::io;
use std::path::PathBuf;

/// Everything that can go wrong while loading or running extensions.
#[derive(Debug, thiserror::Error)]
pub enum ExtensionError {
    /// A file or folder could not be read.
    #[error("{}: {source}", .path.display())]
    Io {
        /// File or folder that failed.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: io::Error,
    },
    /// `extension.toml` is malformed or breaks a rule.
    #[error("{}{}: {message}", .path.display(), Line(*.line))]
    Manifest {
        /// Manifest file.
        path: PathBuf,
        /// 1-based line of the offending entry, when known.
        line: Option<usize>,
        /// What is wrong.
        message: String,
    },
    /// Two extensions declare the same id.
    #[error("{}: extension id `{id}` is already used by {}", .path.display(), .first.display())]
    Duplicate {
        /// The repeated id.
        id: String,
        /// Manifest of the extension that was rejected.
        path: PathBuf,
        /// Manifest of the extension that kept the id.
        first: PathBuf,
    },
    /// No registered extension declares the command.
    #[error("unknown command `{0}`")]
    UnknownCommand(String),
    /// The command's extension is not running and does not start on that command.
    #[error("extension `{extension}` is not active and does not activate on command `{command}`")]
    NotActivated {
        /// Extension that owns the command.
        extension: String,
        /// The requested command.
        command: String,
    },
    /// No registered extension declares the view.
    #[error("unknown view `{0}`")]
    UnknownView(String),
    /// The view's extension is not running and does not start when the view is shown.
    #[error("extension `{extension}` is not active and does not activate on view `{view}`")]
    ViewNotActivated {
        /// Extension that owns the view.
        extension: String,
        /// The requested view.
        view: String,
    },
    /// No registered extension declares the test provider.
    #[error("unknown test provider `{0}`")]
    UnknownProvider(String),
    /// No registered extension declares the debugger.
    #[error("unknown debugger `{0}`")]
    UnknownDebugger(String),
    /// The extension's Luau VM or thread could not be started.
    #[error("extension `{extension}`: {message}")]
    Start {
        /// Extension that failed to start.
        extension: String,
        /// What went wrong.
        message: String,
    },
}

struct Line(Option<usize>);

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(line) => write!(f, ":{line}"),
            None => Ok(()),
        }
    }
}
