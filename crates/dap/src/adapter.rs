//! The debug adapters Vireo knows, and which of them are on this machine. Nothing is ever
//! downloaded: an adapter that is not installed is reported as missing, with how to get it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::DapError;
use crate::client::{AdapterCommand, Connection};

/// A debug adapter Vireo can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdapterKind {
    /// `CodeLLDB`: LLDB for Rust, C and C++, which listens on a local port.
    CodeLldb,
    /// `lldb-dap`, which comes with LLVM (once called `lldb-vscode`), over standard streams.
    LldbDap,
    /// `debugpy`, for Python, started through the interpreter that has it.
    DebugPy,
}

impl AdapterKind {
    /// Every adapter, in the order they are preferred for the languages they share.
    pub const ALL: [Self; 3] = [Self::CodeLldb, Self::LldbDap, Self::DebugPy];

    /// The name launch configurations call it by.
    pub fn id(self) -> &'static str {
        match self {
            Self::CodeLldb => "codelldb",
            Self::LldbDap => "lldb-dap",
            Self::DebugPy => "debugpy",
        }
    }

    /// The name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Self::CodeLldb => "CodeLLDB",
            Self::LldbDap => "LLDB DAP",
            Self::DebugPy => "debugpy",
        }
    }

    /// What it debugs.
    pub fn languages(self) -> &'static str {
        match self {
            Self::CodeLldb | Self::LldbDap => "Rust, C and C++",
            Self::DebugPy => "Python",
        }
    }

    /// How to get it, for the message that says it is missing.
    pub fn install_hint(self) -> &'static str {
        match self {
            Self::CodeLldb => "Install CodeLLDB and put `codelldb` on the PATH.",
            Self::LldbDap => "Install LLVM and put `lldb-dap` on the PATH.",
            Self::DebugPy => "Install it with `python -m pip install debugpy`.",
        }
    }

    /// The adapter a launch configuration names, by its id or by the type other editors use.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "codelldb" | "lldb" => Some(Self::CodeLldb),
            "lldb-dap" | "lldb-vscode" => Some(Self::LldbDap),
            "debugpy" | "python" => Some(Self::DebugPy),
            _ => None,
        }
    }

    /// The executables that can be the adapter, looked for on the `PATH` in turn.
    fn programs(self) -> &'static [&'static str] {
        match self {
            Self::CodeLldb => &["codelldb"],
            Self::LldbDap => &["lldb-dap", "lldb-vscode"],
            Self::DebugPy => &["python", "python3", "py"],
        }
    }

    /// How the adapter is started, once its executable is `program`.
    fn command(self, program: PathBuf) -> AdapterCommand {
        let (args, connection) = match self {
            Self::CodeLldb => (
                vec!["--port".to_owned(), "{port}".to_owned()],
                Connection::Tcp,
            ),
            Self::LldbDap => (Vec::new(), Connection::Stdio),
            Self::DebugPy => (
                vec!["-m".to_owned(), "debugpy.adapter".to_owned()],
                Connection::Stdio,
            ),
        };
        AdapterCommand {
            program,
            args,
            cwd: None,
            env: Vec::new(),
            connection,
        }
    }
}

/// An adapter that is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// Which one.
    pub kind: AdapterKind,
    /// How to start it.
    pub command: AdapterCommand,
}

impl Adapter {
    /// The adapter of `kind` at `program`, which has not been checked.
    pub fn at(kind: AdapterKind, program: PathBuf) -> Self {
        Self {
            kind,
            command: kind.command(program),
        }
    }
}

/// Finds the adapter of `kind`: the executable at `configured` when there is one, otherwise
/// the first the `PATH` has. What is missing is named in the error, and
/// [`AdapterKind::install_hint`] says how to get it. Looks at the disk and may run `python`, so it belongs in the
/// background.
pub fn find(kind: AdapterKind, configured: Option<&Path>) -> Result<Adapter, DapError> {
    if let Some(path) = configured {
        let program =
            which::which(path).map_err(|_| DapError::NotFound(path.display().to_string()))?;
        return Ok(Adapter::at(kind, program));
    }
    let program = kind
        .programs()
        .iter()
        .filter_map(|name| which::which(name).ok())
        .find(|program| kind != AdapterKind::DebugPy || has_debugpy(program));
    program
        .map(|program| Adapter::at(kind, program))
        .ok_or_else(|| DapError::NotFound(kind.label().to_owned()))
}

/// Every adapter that is installed. Runs `python`, so it belongs in the background.
pub fn detect() -> Vec<Adapter> {
    AdapterKind::ALL
        .into_iter()
        .filter_map(|kind| find(kind, None).ok())
        .collect()
}

/// Whether the interpreter at `python` can import `debugpy`.
fn has_debugpy(python: &Path) -> bool {
    let mut command = Command::new(python);
    command
        .args(["-c", "import debugpy"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    command.status().is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_configurations_name_adapters_the_way_other_editors_do() {
        assert_eq!(AdapterKind::from_name("lldb"), Some(AdapterKind::CodeLldb));
        assert_eq!(
            AdapterKind::from_name("CodeLLDB"),
            Some(AdapterKind::CodeLldb)
        );
        assert_eq!(
            AdapterKind::from_name("lldb-vscode"),
            Some(AdapterKind::LldbDap)
        );
        assert_eq!(AdapterKind::from_name("python"), Some(AdapterKind::DebugPy));
        assert_eq!(AdapterKind::from_name("gdb"), None);
        for kind in AdapterKind::ALL {
            assert_eq!(AdapterKind::from_name(kind.id()), Some(kind));
        }
    }

    #[test]
    fn codelldb_listens_on_a_port_and_the_others_use_standard_streams() {
        let codelldb = Adapter::at(AdapterKind::CodeLldb, PathBuf::from("codelldb"));
        assert_eq!(codelldb.command.connection, Connection::Tcp);
        assert!(codelldb.command.args.contains(&"{port}".to_owned()));
        let python = Adapter::at(AdapterKind::DebugPy, PathBuf::from("python"));
        assert_eq!(python.command.connection, Connection::Stdio);
        assert_eq!(python.command.args, ["-m", "debugpy.adapter"]);
    }

    #[test]
    fn a_missing_adapter_says_how_to_get_it() {
        let error = find(AdapterKind::LldbDap, Some(Path::new("/no/such/lldb-dap")));

        assert!(matches!(error, Err(DapError::NotFound(_))));
        assert!(
            AdapterKind::DebugPy
                .install_hint()
                .contains("pip install debugpy")
        );
    }
}
