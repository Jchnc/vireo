//! What the arguments of the `vireo` command ask for.
//!
//! The program and the console launcher that the Windows installer puts on the `PATH` read the
//! command line with these rules, so that the launcher knows what the program will do with the
//! arguments before it starts it: whether it opens a window, which the launcher starts in the
//! background and walks away from, or answers in text, which the launcher waits for with the
//! program's output and exit code going where the person's shell sends them.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

pub use vireo_platform::instance::WindowChoice;

/// Prints how long the window took to appear and quits.
pub const STARTUP_TIME_FLAG: &str = "--startup-time";
/// Starts a Vireo of its own even when one is already running.
pub const NEW_INSTANCE_FLAG: &str = "--new-instance";
/// Opens a folder or a file in a new window of the Vireo that runs already.
pub const NEW_WINDOW_FLAG: &str = "--new-window";
/// The short form of [`NEW_WINDOW_FLAG`].
pub const SHORT_NEW_WINDOW_FLAG: &str = "-n";
/// Opens a folder in the window used last, in place of its folder.
pub const REUSE_WINDOW_FLAG: &str = "--reuse-window";
/// The short form of [`REUSE_WINDOW_FLAG`].
pub const SHORT_REUSE_WINDOW_FLAG: &str = "-r";
/// Keeps the terminal the program was started from busy until it ends, and what it prints there.
pub const FOREGROUND_FLAG: &str = "--foreground";
/// Prints the version and quits.
pub const VERSION_FLAG: &str = "--version";
/// The short form of [`VERSION_FLAG`].
pub const SHORT_VERSION_FLAG: &str = "-V";
/// Prints how to use the command and quits.
pub const HELP_FLAG: &str = "--help";
/// The short form of [`HELP_FLAG`].
pub const SHORT_HELP_FLAG: &str = "-h";
/// The first argument of the commands that create, check, package and publish extensions.
pub const EXTENSIONS_COMMAND: &str = "ext";
/// The first argument of the command that looks for a newer version and installs it.
pub const UPDATE_COMMAND: &str = "update";

/// What `vireo --help` prints.
pub const USAGE: &str = "\
Usage: vireo [options] [file or folder] [web address]
       vireo ext <command>
       vireo update [--check]

Opens a file or a folder in Vireo, in the one that runs already, and gives the
terminal back at once. A folder opens as File > Open Folder does: in place of
the folder of the window used last, after asking about files that are not
saved, unless the setting window.open_folders_in_new_window is on; a folder
that a window has open already brings that window forward. A file opens as a
tab. A web address (http:// or https://) opens in a browser tab, beside the
file or folder when one is given.

Options:
  -n, --new-window    open the folder or file in a new window
  -r, --reuse-window  open the folder in the window used last, whatever
                      window.open_folders_in_new_window says
  --new-instance      start a Vireo of its own even when one runs already
  --foreground        stay in the terminal until Vireo ends, and print its log there
  --startup-time      print the microseconds the window took to appear, and quit
  -V, --version       print the version and quit
  -h, --help          print this and quit

Commands:
  ext              create, check, package and publish extensions (vireo ext --help)
  update           look for a newer version and install it (vireo update --help)
";

/// What an argument list that opens Vireo asks for.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    /// Measures the start instead of staying.
    pub print_startup_only: bool,
    /// Starts a Vireo of its own.
    pub new_instance: bool,
    /// In which window of the running Vireo the folder or file opens.
    pub window: WindowChoice,
    /// Stays in the terminal.
    pub foreground: bool,
    /// The file or folder to open.
    pub path: Option<PathBuf>,
    /// Web addresses to show in browser tabs, as `vireo https://localhost:5173` does.
    pub urls: Vec<String>,
}

/// Why a list of arguments does not open anything.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ArgsError {
    /// An option that this version does not have.
    #[error("unknown option: {0}")]
    UnknownOption(String),
    /// A second file or folder: one window opens one.
    #[error("only one file can be opened: {0}")]
    SecondPath(String),
    /// Both a new window and the window used last were asked for.
    #[error("--new-window and --reuse-window ask for different windows")]
    TwoWindows,
}

impl Args {
    /// Whether the program that opens this stays with the terminal: it prints what it was asked
    /// for there, or was asked to stay.
    pub fn stays_in_terminal(&self) -> bool {
        self.foreground || self.print_startup_only
    }
}

/// Reads the arguments that open Vireo: flags, at most one file or folder, and web addresses.
pub fn parse_args(args: impl Iterator<Item = OsString>) -> Result<Args, ArgsError> {
    let mut parsed = Args::default();
    for arg in args {
        if is_web_address(&arg) {
            parsed.urls.push(arg.to_string_lossy().into_owned());
        } else if arg == STARTUP_TIME_FLAG {
            parsed.print_startup_only = true;
        } else if arg == NEW_INSTANCE_FLAG {
            parsed.new_instance = true;
        } else if arg == FOREGROUND_FLAG {
            parsed.foreground = true;
        } else if arg == NEW_WINDOW_FLAG || arg == SHORT_NEW_WINDOW_FLAG {
            parsed.window = chosen(parsed.window, WindowChoice::New)?;
        } else if arg == REUSE_WINDOW_FLAG || arg == SHORT_REUSE_WINDOW_FLAG {
            parsed.window = chosen(parsed.window, WindowChoice::Reuse)?;
        } else if arg.to_string_lossy().starts_with("--") {
            return Err(ArgsError::UnknownOption(arg.to_string_lossy().into_owned()));
        } else if parsed.path.is_some() {
            return Err(ArgsError::SecondPath(arg.to_string_lossy().into_owned()));
        } else {
            parsed.path = Some(PathBuf::from(arg));
        }
    }
    Ok(parsed)
}

/// The window that `asked` stands for once `before` was asked for: the same twice is fine,
/// two kinds are not.
fn chosen(before: WindowChoice, asked: WindowChoice) -> Result<WindowChoice, ArgsError> {
    match before {
        WindowChoice::Settings => Ok(asked),
        same if same == asked => Ok(asked),
        _ => Err(ArgsError::TwoWindows),
    }
}

/// Whether `arg` is a web address that Vireo's browser shows, rather than a file or a folder.
fn is_web_address(arg: &OsStr) -> bool {
    let arg = arg.to_string_lossy().to_ascii_lowercase();
    arg.starts_with("http://") || arg.starts_with("https://")
}

/// Whether the program was started only to say its version.
pub fn asks_for_version(args: &[OsString]) -> bool {
    matches!(args, [only] if only == VERSION_FLAG || only == SHORT_VERSION_FLAG)
}

/// Whether the program was started only to say how it is used.
pub fn asks_for_help(args: &[OsString]) -> bool {
    matches!(args, [only] if only == HELP_FLAG || only == SHORT_HELP_FLAG)
}

/// Whether `args` start one of the commands that answer in text, `vireo ext` and `vireo update`.
pub fn is_command(args: &[OsString]) -> bool {
    matches!(args.first(), Some(first) if first == EXTENSIONS_COMMAND || first == UPDATE_COMMAND)
}

/// How the console launcher hands `vireo <arguments>` to the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// The program opens a window: it is started in the background and the terminal is given
    /// back at once, with no connection to it.
    Window,
    /// The program answers in text, or reports what is wrong with the arguments: it runs to its
    /// end with the terminal's input and output, and the launcher ends with its exit code.
    Terminal,
}

/// How the launcher is to start the program for `args`.
pub fn route(args: &[OsString]) -> Route {
    if is_command(args) || asks_for_version(args) || asks_for_help(args) {
        return Route::Terminal;
    }
    match parse_args(args.iter().cloned()) {
        Ok(parsed) if !parsed.stays_in_terminal() => Route::Window,
        // What stays in the terminal, and what cannot be opened: the program says why.
        Ok(_) | Err(_) => Route::Terminal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn parsed(list: &[&str]) -> Args {
        parse_args(args(list).into_iter()).expect("arguments")
    }

    #[test]
    fn the_version_is_asked_for_alone() {
        assert!(asks_for_version(&args(&["--version"])));
        assert!(asks_for_version(&args(&["-V"])));
        assert!(!asks_for_version(&args(&[])));
        assert!(!asks_for_version(&args(&["--version", "notes.md"])));
        assert!(!asks_for_version(&args(&["ext", "--version"])));
    }

    #[test]
    fn the_help_is_asked_for_alone() {
        assert!(asks_for_help(&args(&["--help"])));
        assert!(asks_for_help(&args(&["-h"])));
        assert!(!asks_for_help(&args(&[])));
        assert!(!asks_for_help(&args(&["--help", "notes.md"])));
        assert!(!asks_for_help(&args(&["ext", "--help"])));
    }

    #[test]
    fn the_flags_and_the_path_are_told_apart() {
        let launch = parsed(&["--new-instance", "--foreground", "project"]);
        assert!(launch.new_instance && launch.foreground && !launch.print_startup_only);
        assert_eq!(launch.path, Some(PathBuf::from("project")));
        assert_eq!(
            parse_args(args(&["--wait"]).into_iter()),
            Err(ArgsError::UnknownOption("--wait".into()))
        );
        assert_eq!(
            parse_args(args(&["a", "b"]).into_iter()),
            Err(ArgsError::SecondPath("b".into()))
        );
    }

    #[test]
    fn the_window_is_the_settings_unless_one_is_asked_for() {
        assert_eq!(parsed(&["project"]).window, WindowChoice::Settings);
        for flag in [NEW_WINDOW_FLAG, SHORT_NEW_WINDOW_FLAG] {
            assert_eq!(parsed(&[flag, "project"]).window, WindowChoice::New);
            // The flag may come after the path, and be given twice.
            assert_eq!(parsed(&["project", flag, flag]).window, WindowChoice::New);
        }
        for flag in [REUSE_WINDOW_FLAG, SHORT_REUSE_WINDOW_FLAG] {
            assert_eq!(parsed(&[flag, "project"]).window, WindowChoice::Reuse);
        }
        assert_eq!(
            parse_args(args(&["-n", "--reuse-window", "."]).into_iter()),
            Err(ArgsError::TwoWindows)
        );
        assert_eq!(
            parse_args(args(&["--new-window", "-r"]).into_iter()),
            Err(ArgsError::TwoWindows)
        );
    }

    #[test]
    fn web_addresses_open_in_the_browser_beside_a_path() {
        let launch = parsed(&[
            "project",
            "http://localhost:5173/",
            "HTTPS://example.com/a b",
        ]);
        assert_eq!(launch.path, Some(PathBuf::from("project")));
        assert_eq!(
            launch.urls,
            ["http://localhost:5173/", "HTTPS://example.com/a b"]
        );
        let only = parsed(&["https://example.com"]);
        assert_eq!(only.path, None);
        assert_eq!(only.urls.len(), 1);
        // A file that is only named like an address is still a file.
        assert_eq!(parsed(&["./https.md"]).urls.len(), 0);
        assert!(parse_args(args(&["a", "b", "https://c.example"]).into_iter()).is_err());
    }

    #[test]
    fn a_launch_stays_in_the_terminal_to_print_or_when_asked() {
        assert!(!parsed(&["."]).stays_in_terminal());
        assert!(!parsed(&["--new-instance", "."]).stays_in_terminal());
        assert!(parsed(&["--foreground", "."]).stays_in_terminal());
        assert!(parsed(&["--startup-time"]).stays_in_terminal());
    }

    #[test]
    fn what_opens_a_window_is_started_in_the_background() {
        for launch in [
            &[][..],
            &["."],
            &["notes.md"],
            &["C:\\Users\\Me\\My Project"],
            &["--new-instance"],
            &["--new-instance", "."],
            &["-n", "."],
            &["--reuse-window", "."],
            &["https://example.com"],
            &[".", "http://localhost:5173"],
            // A file may be named like a command when it is not the first argument.
            &["--new-instance", "update"],
        ] {
            assert_eq!(route(&args(launch)), Route::Window, "{launch:?}");
        }
    }

    #[test]
    fn what_answers_in_text_runs_in_the_terminal() {
        for launch in [
            &["--version"][..],
            &["-V"],
            &["--help"],
            &["-h"],
            &["ext"],
            &["ext", "check", "my-extension"],
            &["update"],
            &["update", "--check"],
            &["--startup-time"],
            &["--foreground", "."],
        ] {
            assert_eq!(route(&args(launch)), Route::Terminal, "{launch:?}");
        }
    }

    #[test]
    fn what_cannot_be_opened_runs_in_the_terminal_to_say_why() {
        for launch in [
            &["--wait", "."][..],
            &["a", "b"],
            &["-n", "-r", "."],
            &["--version", "notes.md"],
            &["--jvm-debug-adapter"],
        ] {
            assert_eq!(route(&args(launch)), Route::Terminal, "{launch:?}");
        }
    }

    #[test]
    fn the_usage_names_every_flag_and_command() {
        for word in [
            STARTUP_TIME_FLAG,
            NEW_INSTANCE_FLAG,
            FOREGROUND_FLAG,
            NEW_WINDOW_FLAG,
            SHORT_NEW_WINDOW_FLAG,
            REUSE_WINDOW_FLAG,
            SHORT_REUSE_WINDOW_FLAG,
            VERSION_FLAG,
            SHORT_VERSION_FLAG,
            HELP_FLAG,
            SHORT_HELP_FLAG,
            EXTENSIONS_COMMAND,
            UPDATE_COMMAND,
        ] {
            assert!(USAGE.contains(word), "{word}");
        }
    }
}
