use std::env;
#[cfg(any(windows, unix, test))]
use std::ffi::OsStr;
#[cfg(any(windows, test))]
use std::fs;
use std::path::{Path, PathBuf};

use crate::snapshot::CursorShape;

/// How to start a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalOptions {
    /// Program to run. `None` picks the platform's default interactive shell:
    /// `pwsh.exe`, then `powershell.exe`, then `%COMSPEC%` on Windows, and
    /// `$SHELL`, then `/bin/sh` elsewhere.
    pub shell: Option<PathBuf>,
    /// Arguments for [`shell`](Self::shell). Empty uses the defaults of the
    /// detected shell when `shell` is `None`.
    pub args: Vec<String>,
    /// Directory the shell starts in. `None` inherits the current directory.
    pub working_dir: Option<PathBuf>,
    /// Extra environment variables, applied after the built-in `TERM` and
    /// `COLORTERM` so a caller can override them on purpose.
    pub env: Vec<(String, String)>,
    /// Initial width in cells.
    pub columns: u16,
    /// Initial height in cells.
    pub rows: u16,
    /// Lines of history kept above the screen.
    pub scrollback: usize,
    /// The shape of the cursor, until a program asks for another.
    pub cursor: CursorShape,
    /// A command line for the shell to run, which ends with it. `args` do
    /// not apply then: the shell is told to run the line, as
    /// [`ShellKind::command_args`] says.
    pub command: Option<String>,
    /// Starts the shell with integration, which has it mark where each command and its output
    /// are, with this prompt; see [`blocks`](crate::Blocks). `None` starts it as it is. Only
    /// PowerShell, bash, zsh and fish take it, and not when [`command`](Self::command) is set.
    pub prompt: Option<PromptStyle>,
}

/// The prompt of a shell that has integration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PromptStyle {
    /// An arrow: the folder and the branch are drawn by the terminal above it.
    #[default]
    Minimal,
    /// The prompt the user set up.
    Shell,
}

impl PromptStyle {
    /// The word the scripts of the integration know it by.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Shell => "shell",
        }
    }
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            shell: None,
            args: Vec::new(),
            working_dir: None,
            env: Vec::new(),
            columns: 80,
            rows: 24,
            scrollback: 10_000,
            cursor: CursorShape::Block,
            command: None,
            prompt: None,
        }
    }
}

/// How a shell takes a command line and quotes what it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellKind {
    /// `sh`, `bash`, `zsh`, `fish` and alike.
    Posix,
    /// `pwsh` and Windows PowerShell.
    PowerShell,
    /// `cmd.exe`.
    Cmd,
}

impl ShellKind {
    /// The kind of the shell at `path`; unknown programs read as POSIX.
    pub fn of(path: &Path) -> Self {
        let name = path
            .file_stem()
            .map(|name| name.to_string_lossy().to_lowercase());
        match name.as_deref() {
            Some("pwsh" | "powershell") => Self::PowerShell,
            Some("cmd") => Self::Cmd,
            _ => Self::Posix,
        }
    }

    /// `argument` as one word of a command line for this shell.
    pub fn quote(self, argument: &str) -> String {
        let plain = |c: char| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '+' | '-' | '.' | '/' | ':' | '=')
                || (c == '\\' && self != Self::Posix)
        };
        // PowerShell splits an option such as `-Dmaven.test=1` at its dot when it hands it to a
        // program, so Maven and the like get `-Dmaven` and `.test=1`.
        let splits =
            self == Self::PowerShell && argument.starts_with('-') && argument.contains('.');
        if !argument.is_empty() && !splits && argument.chars().all(plain) {
            return argument.to_owned();
        }
        match self {
            Self::Posix => format!("'{}'", argument.replace('\'', r"'\''")),
            Self::PowerShell => format!("'{}'", argument.replace('\'', "''")),
            Self::Cmd => format!("\"{}\"", argument.replace('"', "\"\"")),
        }
    }

    /// `path` as the program word of a command line: quoted like an
    /// argument, and run with `&` in PowerShell, which a quoted word needs.
    pub fn program(self, path: &str) -> String {
        let quoted = self.quote(path);
        if self == Self::PowerShell && quoted != path {
            format!("& {quoted}")
        } else {
            quoted
        }
    }

    /// The arguments that make the shell run `command` and exit.
    fn command_args(self, command: &str) -> Vec<String> {
        let line = command.to_owned();
        match self {
            Self::Posix if cfg!(target_os = "macos") => {
                vec!["-l".to_owned(), "-c".to_owned(), line]
            }
            Self::Posix => vec!["-c".to_owned(), line],
            Self::PowerShell => vec!["-NoLogo".to_owned(), "-Command".to_owned(), line],
            Self::Cmd => vec!["/d".to_owned(), "/c".to_owned(), line],
        }
    }
}

/// The kind of shell `options` starts.
pub fn shell_kind(options: &TerminalOptions) -> ShellKind {
    match &options.shell {
        Some(path) => ShellKind::of(path),
        None => ShellKind::of(&default_shell().0),
    }
}

/// The program of the shell `options` start, whether it is named or the default.
pub(crate) fn shell_program(options: &TerminalOptions) -> PathBuf {
    options.shell.clone().unwrap_or_else(|| default_shell().0)
}

/// Program and arguments to hand to the pseudo-terminal backend.
pub(crate) fn shell_command(options: &TerminalOptions) -> (String, Vec<String>) {
    if let Some(command) = &options.command {
        let kind = shell_kind(options);
        let path = options.shell.clone().unwrap_or_else(|| default_shell().0);
        return (program_string(&path), kind.command_args(command));
    }
    if let Some(path) = &options.shell {
        return (program_string(path), options.args.clone());
    }
    let (path, default_args) = default_shell();
    let args = if options.args.is_empty() {
        default_args
    } else {
        options.args.clone()
    };
    (program_string(&path), args)
}

/// The Windows backend pastes the program into a command line verbatim, so a
/// path with spaces has to be quoted here.
fn program_string(path: &Path) -> String {
    let text = path.to_string_lossy().into_owned();
    if cfg!(windows) && text.contains(' ') && !text.starts_with('"') {
        format!("\"{text}\"")
    } else {
        text
    }
}

#[cfg(windows)]
fn default_shell() -> (PathBuf, Vec<String>) {
    let search_path = env::var_os("PATH").unwrap_or_default();
    pick_windows_shell(&search_path, env::var_os("COMSPEC").as_deref())
}

#[cfg(windows)]
fn pick_windows_shell(search_path: &OsStr, comspec: Option<&OsStr>) -> (PathBuf, Vec<String>) {
    let powershell = find_in_path("pwsh.exe", search_path)
        .or_else(|| find_in_path("powershell.exe", search_path));
    if let Some(path) = powershell {
        return (path, vec!["-NoLogo".to_owned()]);
    }
    let cmd = comspec.map_or_else(|| PathBuf::from("cmd.exe"), PathBuf::from);
    (cmd, Vec::new())
}

#[cfg(not(windows))]
fn default_shell() -> (PathBuf, Vec<String>) {
    pick_unix_shell(env::var_os("SHELL").as_deref())
}

/// The shell of the login environment's `SHELL`, or `/bin/sh` when there is none, which a
/// desktop launcher without a login shell above it may well not have.
#[cfg(any(not(windows), test))]
fn pick_unix_shell(shell_variable: Option<&OsStr>) -> (PathBuf, Vec<String>) {
    let shell = shell_variable
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("/bin/sh"), PathBuf::from);
    // A GUI app does not inherit a login environment on macOS, so the shell
    // has to be a login shell to see the user's PATH.
    let args = if cfg!(target_os = "macos") {
        vec!["-l".to_owned()]
    } else {
        Vec::new()
    };
    (shell, args)
}

/// First `name` found in the directories of `search_path`.
///
/// `symlink_metadata` rather than `is_file`: Microsoft Store programs such as
/// `pwsh.exe` are reparse points that `metadata` refuses to follow.
#[cfg(any(windows, test))]
fn find_in_path(name: &str, search_path: &OsStr) -> Option<PathBuf> {
    env::split_paths(search_path)
        .map(|dir| dir.join(name))
        .find(|candidate| fs::symlink_metadata(candidate).is_ok_and(|meta| !meta.is_dir()))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use super::*;

    fn join(dirs: &[&Path]) -> OsString {
        env::join_paths(dirs).expect("paths without separators")
    }

    #[test]
    fn find_in_path_returns_first_match_in_order() {
        let first = tempfile::tempdir().expect("tempdir");
        let second = tempfile::tempdir().expect("tempdir");
        fs::write(second.path().join("tool"), b"").expect("write");
        fs::write(first.path().join("tool"), b"").expect("write");

        let found = find_in_path("tool", &join(&[first.path(), second.path()]));

        assert_eq!(found, Some(first.path().join("tool")));
    }

    #[test]
    fn find_in_path_skips_directories_and_missing_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("tool")).expect("mkdir");

        assert_eq!(find_in_path("tool", &join(&[dir.path()])), None);
        assert_eq!(find_in_path("other", &join(&[dir.path()])), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_prefers_pwsh_then_powershell_then_comspec() {
        let both = tempfile::tempdir().expect("tempdir");
        fs::write(both.path().join("pwsh.exe"), b"").expect("write");
        fs::write(both.path().join("powershell.exe"), b"").expect("write");
        let only_legacy = tempfile::tempdir().expect("tempdir");
        fs::write(only_legacy.path().join("powershell.exe"), b"").expect("write");
        let empty = tempfile::tempdir().expect("tempdir");
        let comspec = OsString::from(r"C:\Windows\System32\cmd.exe");

        let (shell, args) = pick_windows_shell(&join(&[both.path()]), Some(&comspec));
        assert_eq!(shell, both.path().join("pwsh.exe"));
        assert_eq!(args, ["-NoLogo"]);

        let (shell, _) = pick_windows_shell(&join(&[only_legacy.path()]), Some(&comspec));
        assert_eq!(shell, only_legacy.path().join("powershell.exe"));

        let (shell, args) = pick_windows_shell(&join(&[empty.path()]), Some(&comspec));
        assert_eq!(shell, PathBuf::from(&comspec));
        assert_eq!(args, Vec::<String>::new());

        let (shell, _) = pick_windows_shell(&join(&[empty.path()]), None);
        assert_eq!(shell, PathBuf::from("cmd.exe"));
    }

    #[test]
    fn unix_starts_the_shell_of_the_login_environment_or_sh() {
        let (shell, args) = pick_unix_shell(Some(OsStr::new("/usr/bin/fish")));
        assert_eq!(shell, PathBuf::from("/usr/bin/fish"));
        // Only macOS starts a login shell, since a launcher there has no login environment.
        assert_eq!(args.is_empty(), !cfg!(target_os = "macos"));
        for missing in [None, Some(OsStr::new(""))] {
            assert_eq!(pick_unix_shell(missing).0, PathBuf::from("/bin/sh"));
        }
    }

    #[test]
    fn the_shells_of_linux_are_all_posix_for_quoting() {
        for shell in [
            "/bin/bash",
            "/usr/bin/zsh",
            "/usr/bin/fish",
            "/bin/dash",
            "/bin/sh",
        ] {
            assert_eq!(ShellKind::of(Path::new(shell)), ShellKind::Posix);
        }
    }

    #[cfg(windows)]
    #[test]
    fn program_with_spaces_is_quoted_on_windows() {
        let options = TerminalOptions {
            shell: Some(PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe")),
            args: vec!["-NoLogo".to_owned()],
            ..TerminalOptions::default()
        };

        let (program, args) = shell_command(&options);

        assert_eq!(program, r#""C:\Program Files\PowerShell\7\pwsh.exe""#);
        assert_eq!(args, ["-NoLogo"]);
    }

    #[test]
    fn shells_are_told_apart_by_their_program() {
        assert_eq!(ShellKind::of(Path::new("pwsh.exe")), ShellKind::PowerShell);
        assert_eq!(ShellKind::of(Path::new("CMD.EXE")), ShellKind::Cmd);
        assert_eq!(ShellKind::of(Path::new("/usr/bin/zsh")), ShellKind::Posix);
        assert_eq!(ShellKind::of(Path::new("nu")), ShellKind::Posix);
    }

    #[cfg(windows)]
    #[test]
    fn windows_shells_are_told_apart_by_their_folder_and_name() {
        assert_eq!(
            ShellKind::of(Path::new(
                r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE"
            )),
            ShellKind::PowerShell
        );
        assert_eq!(
            ShellKind::of(Path::new(r"C:\Windows\System32\cmd.exe")),
            ShellKind::Cmd
        );
    }

    #[cfg(unix)]
    #[test]
    fn powershell_on_unix_is_told_by_its_program() {
        assert_eq!(
            ShellKind::of(Path::new("/opt/microsoft/powershell/7/pwsh")),
            ShellKind::PowerShell
        );
        assert_eq!(
            ShellKind::of(Path::new("/usr/bin/pwsh")),
            ShellKind::PowerShell
        );
    }

    #[test]
    fn plain_words_stay_as_they_are() {
        for kind in [ShellKind::Posix, ShellKind::PowerShell, ShellKind::Cmd] {
            assert_eq!(kind.quote("--release"), "--release");
            assert_eq!(kind.quote("src/main.rs"), "src/main.rs");
            assert_eq!(kind.quote("RUST_LOG=debug"), "RUST_LOG=debug");
        }
        assert_eq!(ShellKind::Cmd.quote(r"C:\bin\tool.exe"), r"C:\bin\tool.exe");
        assert_eq!(ShellKind::Posix.quote(r"a\b"), r"'a\b'");
    }

    #[test]
    fn words_with_spaces_or_specials_are_quoted_for_their_shell() {
        assert_eq!(ShellKind::Posix.quote("two words"), "'two words'");
        assert_eq!(ShellKind::Posix.quote("it's"), r"'it'\''s'");
        assert_eq!(ShellKind::Posix.quote("$HOME;ls"), "'$HOME;ls'");
        assert_eq!(ShellKind::Posix.quote(""), "''");
        assert_eq!(ShellKind::PowerShell.quote("two words"), "'two words'");
        assert_eq!(ShellKind::PowerShell.quote("it's"), "'it''s'");
        assert_eq!(ShellKind::PowerShell.quote("a,b"), "'a,b'");
        // An option with a dot is split by PowerShell unless it is quoted, which the other
        // shells and the words without a leading dash do not need.
        assert_eq!(
            ShellKind::PowerShell.quote("-Dsurefire.failIfNoSpecifiedTests=false"),
            "'-Dsurefire.failIfNoSpecifiedTests=false'"
        );
        assert_eq!(ShellKind::PowerShell.quote("a.rs"), "a.rs");
        assert_eq!(ShellKind::PowerShell.quote("-q"), "-q");
        assert_eq!(ShellKind::Posix.quote("-Da.b=c"), "-Da.b=c");
        assert_eq!(ShellKind::PowerShell.quote("@list"), "'@list'");
        assert_eq!(ShellKind::Cmd.quote("two words"), r#""two words""#);
        assert_eq!(ShellKind::Cmd.quote(r#"say "hi""#), r#""say ""hi""""#);
        assert_eq!(ShellKind::Cmd.quote(""), r#""""#);
    }

    #[test]
    fn a_command_line_is_handed_to_the_shell_in_its_own_way() {
        let options = |shell: &str| TerminalOptions {
            shell: Some(PathBuf::from(shell)),
            args: vec!["-i".to_owned()],
            command: Some("cargo build".to_owned()),
            ..TerminalOptions::default()
        };

        let (program, args) = shell_command(&options("pwsh"));
        assert_eq!(program, "pwsh");
        assert_eq!(args, ["-NoLogo", "-Command", "cargo build"]);

        let (_, args) = shell_command(&options("cmd.exe"));
        assert_eq!(args, ["/d", "/c", "cargo build"]);

        let (_, args) = shell_command(&options("/bin/bash"));
        assert_eq!(args.last().map(String::as_str), Some("cargo build"));
        assert!(args.contains(&"-c".to_owned()));
        assert!(!args.contains(&"-i".to_owned()));
    }

    #[test]
    fn the_kind_follows_the_shell_that_would_start() {
        let options = TerminalOptions {
            shell: Some(PathBuf::from("pwsh")),
            ..TerminalOptions::default()
        };
        assert_eq!(shell_kind(&options), ShellKind::PowerShell);
        // Whichever shell is the default, it is one of the three.
        let _ = shell_kind(&TerminalOptions::default());
    }

    #[test]
    fn explicit_shell_keeps_its_arguments() {
        let options = TerminalOptions {
            shell: Some(PathBuf::from("tool")),
            args: vec!["-c".to_owned(), "x".to_owned()],
            ..TerminalOptions::default()
        };

        let (program, args) = shell_command(&options);

        assert_eq!(program, "tool");
        assert_eq!(args, ["-c", "x"]);
    }

    #[test]
    fn default_shell_applies_caller_arguments_over_defaults() {
        let options = TerminalOptions {
            args: vec!["-x".to_owned()],
            ..TerminalOptions::default()
        };

        let (_, args) = shell_command(&options);

        assert_eq!(args, ["-x"]);
    }
}
