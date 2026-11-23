use std::env;
#[cfg(any(windows, test))]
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
        }
    }
}

/// Program and arguments to hand to the pseudo-terminal backend.
pub(crate) fn shell_command(options: &TerminalOptions) -> (String, Vec<String>) {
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
    let shell = env::var_os("SHELL")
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
