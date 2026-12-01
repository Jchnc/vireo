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
    /// `js-debug` (`vscode-js-debug`), for Node and TypeScript, run by Node as a server that
    /// takes one connection for each session it opens.
    JsDebug,
    /// Vireo's own debugger of the Java virtual machine, for Java and Kotlin: this program
    /// run again as an adapter, which talks to the machine of the program with the Java Debug
    /// Wire Protocol. It needs nothing but a JDK.
    Jvm,
    /// The Java debugger of Microsoft, a plugin of the Java language server, which starts a
    /// debug server of its own for each session and says which port it listens on; see
    /// [`crate::java`].
    JavaDebug,
    /// `Delve`, the Go debugger, which speaks the protocol itself in its `dap` mode: it listens
    /// on a local port, builds the program or its tests, and runs them.
    Delve,
}

/// The argument that makes Vireo's own program an adapter of the Java virtual machine.
pub const JVM_ADAPTER_FLAG: &str = "--jvm-debug-adapter";

impl AdapterKind {
    /// Every adapter, in the order they are preferred for the languages they share.
    pub const ALL: [Self; 7] = [
        Self::CodeLldb,
        Self::LldbDap,
        Self::DebugPy,
        Self::JsDebug,
        Self::Jvm,
        Self::JavaDebug,
        Self::Delve,
    ];

    /// The name launch configurations call it by.
    pub fn id(self) -> &'static str {
        match self {
            Self::CodeLldb => "codelldb",
            Self::LldbDap => "lldb-dap",
            Self::DebugPy => "debugpy",
            Self::JsDebug => "js-debug",
            Self::Jvm => "jvm",
            Self::JavaDebug => "java-debug",
            Self::Delve => "delve",
        }
    }

    /// The name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Self::CodeLldb => "CodeLLDB",
            Self::LldbDap => "LLDB DAP",
            Self::DebugPy => "debugpy",
            Self::JsDebug => "js-debug",
            Self::Jvm => "Java and Kotlin",
            Self::JavaDebug => "Java Debug plugin",
            Self::Delve => "Delve",
        }
    }

    /// What it debugs.
    pub fn languages(self) -> &'static str {
        match self {
            Self::CodeLldb | Self::LldbDap => "Rust, C and C++",
            Self::DebugPy => "Python",
            Self::JsDebug => "JavaScript and TypeScript",
            Self::Jvm => "Java and Kotlin",
            Self::JavaDebug => "Java",
            Self::Delve => "Go",
        }
    }

    /// How to get it, for the message that says it is missing.
    pub fn install_hint(self) -> &'static str {
        match self {
            Self::CodeLldb => "Install CodeLLDB and put `codelldb` on the PATH.",
            Self::LldbDap => "Install LLVM and put `lldb-dap` on the PATH.",
            Self::DebugPy => "Install it with `python -m pip install debugpy`.",
            Self::JsDebug => {
                "It needs Node.js on the PATH and js-debug: unpack js-debug-dap from the \
                 releases of microsoft/vscode-js-debug, and name its src/dapDebugServer.js as \
                 the \"adapterPath\". The copy that VS Code carries is found by itself."
            }
            Self::Jvm => {
                "It needs a JDK: install one, such as Eclipse Temurin from adoptium.net, or name \n                 its folder as JAVA_HOME."
            }
            Self::JavaDebug => {
                "It runs inside the Java language server: put `jdtls` on the PATH, and the jar \
                 of the java-debug plugin (com.microsoft.java.debug.plugin, from Maven Central) \
                 in the java-debug folder of Vireo's configuration, or name it in \
                 VIREO_JAVA_DEBUG_PLUGIN. The one that VS Code's Java debugger carries is found \
                 by itself."
            }
            Self::Delve => {
                "Install it with `go install github.com/go-delve/delve/cmd/dlv@latest`, which                  puts `dlv` in the bin folder of GOPATH; Vireo looks there and on the PATH."
            }
        }
    }

    /// The adapter a launch configuration names, by its id or by the type other editors use.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "codelldb" | "lldb" => Some(Self::CodeLldb),
            "lldb-dap" | "lldb-vscode" => Some(Self::LldbDap),
            "debugpy" | "python" => Some(Self::DebugPy),
            "js-debug" | "pwa-node" | "node" | "node2" => Some(Self::JsDebug),
            "jvm" | "java" | "kotlin" | "jdk" => Some(Self::Jvm),
            "java-debug" | "jdtls" => Some(Self::JavaDebug),
            "delve" | "dlv" | "dlv-dap" | "go" => Some(Self::Delve),
            _ => None,
        }
    }

    /// The executables that can be the adapter, looked for on the `PATH` in turn.
    fn programs(self) -> &'static [&'static str] {
        match self {
            Self::CodeLldb => &["codelldb"],
            Self::LldbDap => &["lldb-dap", "lldb-vscode"],
            Self::DebugPy => &["python", "python3", "py"],
            Self::JsDebug => &["node"],
            Self::Delve => &["dlv"],
            Self::Jvm | Self::JavaDebug => &[],
        }
    }

    /// How the adapter is started, once its executable is `program`.
    fn command(self, program: PathBuf) -> AdapterCommand {
        let (args, connection) = match self {
            Self::CodeLldb => (
                vec!["--port".to_owned(), "{port}".to_owned()],
                Connection::Tcp,
            ),
            // The adapter of a Java session is the language server's, which is no process of
            // its own: [`find`] never answers with this.
            Self::LldbDap | Self::JavaDebug => (Vec::new(), Connection::Stdio),
            Self::Jvm => (vec![JVM_ADAPTER_FLAG.to_owned()], Connection::Stdio),
            Self::DebugPy => (
                vec!["-m".to_owned(), "debugpy.adapter".to_owned()],
                Connection::Stdio,
            ),
            // The script goes in front of these, where it is known: `Adapter::js_debug`.
            Self::JsDebug => (
                vec!["{port}".to_owned(), LOOPBACK.to_owned()],
                Connection::Server,
            ),
            Self::Delve => (
                vec!["dap".to_owned(), format!("--listen={LOOPBACK}:{{port}}")],
                Connection::Tcp,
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

/// Where js-debug and Delve listen: an address, because "localhost" may be the IPv6 one, which
/// the client does not connect to.
const LOOPBACK: &str = "127.0.0.1";

/// The script that is js-debug's server, in the folder it is unpacked to or one that holds it.
const JS_DEBUG_SCRIPT: &str = "dapDebugServer.js";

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

    /// js-debug, run by the Node at `node`, from the server script `script`.
    pub fn js_debug(node: PathBuf, script: &Path) -> Self {
        let mut command = AdapterKind::JsDebug.command(node);
        command.args.insert(0, script.display().to_string());
        command.cwd = script.parent().map(Path::to_path_buf);
        Self {
            kind: AdapterKind::JsDebug,
            command,
        }
    }
}

/// Finds the adapter of `kind`: the executable at `configured` when there is one, otherwise
/// the first the `PATH` has. What is missing is named in the error, and
/// [`AdapterKind::install_hint`] says how to get it. Looks at the disk and may run `python`, so it belongs in the
/// background.
pub fn find(kind: AdapterKind, configured: Option<&Path>) -> Result<Adapter, DapError> {
    if kind == AdapterKind::JsDebug {
        return find_js_debug(configured);
    }
    if kind == AdapterKind::Jvm {
        // Vireo is the adapter: it runs again with a flag. The JDK is the session's to find.
        let program =
            std::env::current_exe().map_err(|_| DapError::NotFound(kind.label().to_owned()))?;
        return Ok(Adapter::at(kind, program));
    }
    if kind == AdapterKind::JavaDebug {
        // It runs inside the language server, which the editor asks for it.
        return Err(DapError::NotFound(kind.label().to_owned()));
    }
    if kind == AdapterKind::Delve && configured.is_none() {
        return find_delve();
    }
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

/// Finds Delve: `dlv` on the `PATH`, or in the folders `go install` puts it in, which are
/// often not on it.
fn find_delve() -> Result<Adapter, DapError> {
    let kind = AdapterKind::Delve;
    let program = which::which("dlv")
        .ok()
        .or_else(|| {
            delve_places()
                .into_iter()
                .map(|folder| folder.join(DELVE_PROGRAM))
                .find(|program| program.is_file())
        })
        .ok_or_else(|| DapError::NotFound(kind.label().to_owned()))?;
    Ok(Adapter::at(kind, program))
}

/// The name of Delve's executable.
const DELVE_PROGRAM: &str = if cfg!(windows) { "dlv.exe" } else { "dlv" };

/// The folders `go install` puts programs in: `GOBIN`, the `bin` of each folder of `GOPATH`,
/// and the `go/bin` of the home folder, which is where `GOPATH` points by default.
fn delve_places() -> Vec<PathBuf> {
    let from = |variable: &str| std::env::var_os(variable);
    let mut places: Vec<PathBuf> = from("GOBIN").map(PathBuf::from).into_iter().collect();
    if let Some(paths) = from("GOPATH") {
        places.extend(std::env::split_paths(&paths).map(|path| path.join("bin")));
    }
    let home = from("USERPROFILE").or_else(|| from("HOME"));
    places.extend(home.map(|home| PathBuf::from(home).join("go/bin")));
    places
}

/// Finds js-debug: the server script that `configured` is or holds, or else the one a VS Code
/// that is installed carries.
fn find_js_debug(configured: Option<&Path>) -> Result<Adapter, DapError> {
    let node = which::which("node").map_err(|_| DapError::NotFound("node".to_owned()))?;
    let script = match configured {
        Some(path) => {
            js_debug_script(path).ok_or_else(|| DapError::NotFound(path.display().to_string()))?
        }
        None => js_debug_places()
            .iter()
            .find_map(|place| js_debug_script(place))
            .ok_or_else(|| DapError::NotFound(AdapterKind::JsDebug.label().to_owned()))?,
    };
    Ok(Adapter::js_debug(node, &script))
}

/// The server script of js-debug that `path` is, or that is in the folder `path`: a release
/// of it unpacked (`js-debug/src`), the extension of VS Code (`src`), or the folder of the
/// script itself.
fn js_debug_script(path: &Path) -> Option<PathBuf> {
    if path.is_file() {
        return Some(path.to_path_buf());
    }
    ["src", "js-debug/src", ""]
        .iter()
        .map(|inside| path.join(inside).join(JS_DEBUG_SCRIPT))
        .find(|script| script.is_file())
}

/// Where a copy of js-debug is likely to be: inside the VS Code that is installed, which has
/// it as a built-in extension, and among the extensions of the user's VS Code.
fn js_debug_places() -> Vec<PathBuf> {
    let from = |variable: &str| std::env::var_os(variable).map(PathBuf::from);
    let installed = [
        from("LOCALAPPDATA").map(|root| root.join("Programs")),
        from("ProgramFiles"),
    ];
    let mut places: Vec<PathBuf> = installed
        .into_iter()
        .flatten()
        .map(|root| root.join("Microsoft VS Code/resources/app/extensions/ms-vscode.js-debug"))
        .collect();
    let extensions = from("USERPROFILE")
        .or_else(|| from("HOME"))
        .map(|home| home.join(".vscode/extensions"));
    if let Some(extensions) = extensions {
        let mut found: Vec<PathBuf> = std::fs::read_dir(extensions)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("ms-vscode.js-debug-"))
            })
            .collect();
        // The newest is tried first.
        found.sort();
        places.extend(found.into_iter().rev());
    }
    places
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
        // Java and Kotlin are Vireo's own debugger's; the plugin is named by what it is.
        for name in ["java", "kotlin", "jvm"] {
            assert_eq!(AdapterKind::from_name(name), Some(AdapterKind::Jvm));
        }
        assert_eq!(
            AdapterKind::from_name("jdtls"),
            Some(AdapterKind::JavaDebug)
        );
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
    fn the_java_debugger_is_this_program_run_again() {
        let adapter = find(AdapterKind::Jvm, None).expect("always there");
        assert_eq!(adapter.command.args, [JVM_ADAPTER_FLAG]);
        assert_eq!(adapter.command.connection, Connection::Stdio);
        assert!(adapter.command.program.is_absolute());
    }

    #[test]
    fn js_debug_listens_on_a_port_and_has_its_own_output() {
        let adapter = Adapter::js_debug(
            PathBuf::from("node"),
            Path::new("/js/src/dapDebugServer.js"),
        );

        assert_eq!(adapter.command.connection, Connection::Server);
        assert_eq!(
            adapter.command.args,
            ["/js/src/dapDebugServer.js", "{port}", "127.0.0.1"]
        );
        for name in ["js-debug", "pwa-node", "node"] {
            assert_eq!(AdapterKind::from_name(name), Some(AdapterKind::JsDebug));
        }
    }

    #[test]
    fn the_server_script_is_found_where_a_release_or_an_extension_keeps_it() {
        let folder = tempfile::tempdir().expect("a folder");
        let release = folder.path().join("js-debug-dap");
        let script = release.join("js-debug/src").join(JS_DEBUG_SCRIPT);
        std::fs::create_dir_all(script.parent().expect("a parent")).expect("folders");
        std::fs::write(&script, "").expect("a script");
        let extension = folder.path().join("extension/src");
        std::fs::create_dir_all(&extension).expect("folders");
        std::fs::write(extension.join(JS_DEBUG_SCRIPT), "").expect("a script");

        assert_eq!(js_debug_script(&release), Some(script.clone()));
        assert_eq!(js_debug_script(&script), Some(script));
        assert_eq!(
            js_debug_script(&folder.path().join("extension")),
            Some(extension.join(JS_DEBUG_SCRIPT))
        );
        assert_eq!(js_debug_script(&folder.path().join("none")), None);
    }

    #[test]
    fn delve_listens_on_a_port_and_is_named_the_way_go_editors_name_it() {
        let delve = Adapter::at(AdapterKind::Delve, PathBuf::from("dlv"));
        assert_eq!(delve.command.args, ["dap", "--listen=127.0.0.1:{port}"]);
        // The program it runs shares its output streams.
        assert_eq!(delve.command.connection, Connection::Tcp);
        for name in ["delve", "dlv", "go"] {
            assert_eq!(AdapterKind::from_name(name), Some(AdapterKind::Delve));
        }
        assert!(
            AdapterKind::Delve
                .install_hint()
                .contains("go install github.com/go-delve/delve/cmd/dlv@latest")
        );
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
