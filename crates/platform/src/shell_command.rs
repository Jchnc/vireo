//! The `vireo` command of a terminal on macOS.
//!
//! An application on a Mac is a bundle that no terminal has on its `PATH`. Installing the command
//! writes a small script, `vireo`, that starts the program inside the bundle, so that `vireo .`
//! and `vireo notes.md` work from any terminal. It goes where a terminal looks without a change to
//! its configuration:
//!
//! 1. `/usr/local/bin`, when the person may write there;
//! 2. else `~/.local/bin`, when that folder is on the `PATH` already;
//! 3. else `/usr/local/bin` after all, which the system asks an administrator's password for.
//!
//! The script names its program by the whole path, so it works wherever the shell's `PATH` and
//! working folder are, and falls back on asking the system for the application when the bundle has
//! moved. A `vireo` that Vireo did not write is never replaced or removed.
//!
//! Everything that decides, writes the script or quotes a word for a shell is the same on every
//! system and is tested everywhere; only [`install`] and [`uninstall`] do anything, and only on
//! the systems that have Unix files.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The name of the command.
pub const COMMAND: &str = "vireo";

/// The folder both the system and the shells of a Mac look in.
pub const SYSTEM_FOLDER: &str = "/usr/local/bin";

/// What every launcher this module writes says, which is how it tells its own from another
/// program's `vireo`.
const SIGNATURE: &str = "# Installed by Vireo";

/// Why the command was not installed or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The person closed the window that asks for an administrator's password.
    Cancelled,
    /// Anything else, in words fit to show.
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("it was cancelled"),
            Self::Failed(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Self {
        Self::Failed(err.to_string())
    }
}

/// `text` as one word of a shell: in single quotes, which keep every character as it is.
fn shell_word(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` as a string of `AppleScript`, which a backslash or a double quote would end.
fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// The script that starts the program of the bundle at `program`.
pub fn launcher_script(program: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         # Starts Vireo from a terminal: vireo [file or folder]\n\
         {SIGNATURE} (Shell Command: Install '{COMMAND}' in PATH); Uninstall removes it.\n\
         program={}\n\
         if [ -x \"$program\" ]; then\n\
         \x20   exec \"$program\" \"$@\"\n\
         fi\n\
         # The application was moved: let the system find it.\n\
         exec open -a Vireo \"$@\"\n",
        shell_word(&program.to_string_lossy())
    )
}

/// Whether `text` is a launcher that this module wrote.
pub fn is_launcher(text: &str) -> bool {
    text.starts_with("#!") && text.lines().take(4).any(|line| line.starts_with(SIGNATURE))
}

/// `~/.local/bin` when `path_variable` lists it, which is when a terminal finds what is put there.
pub fn home_folder_on_path(home: Option<&Path>, path_variable: Option<&OsStr>) -> Option<PathBuf> {
    let folder = home?.join(".local").join("bin");
    std::env::split_paths(path_variable?)
        .any(|listed| listed == folder)
        .then_some(folder)
}

/// The arguments of `osascript` that run `command` in a shell with an administrator's rights,
/// which the system asks the person for.
pub fn administrator_arguments(command: &str) -> Vec<OsString> {
    vec![
        "-e".into(),
        format!(
            "do shell script {} with administrator privileges",
            applescript_string(command)
        )
        .into(),
    ]
}

/// The program of a bundle that was opened where it will not stay: macOS runs an application
/// that was just downloaded from a read-only copy that is gone after a restart.
fn check_program(program: &Path) -> Result<(), Error> {
    if program
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(Error::Failed(
            "Vireo was opened from where it was downloaded. Move Vireo.app to the Applications \
             folder, open it from there and try again."
                .to_owned(),
        ));
    }
    Ok(())
}

/// Puts the launcher for `program` where a terminal finds it, and says where.
///
/// An administrator's password is asked for, by the system, only when neither `/usr/local/bin` nor
/// a folder of the person's own that is on the `PATH` can be written to.
pub fn install(program: &Path) -> Result<PathBuf, Error> {
    check_program(program)?;
    #[cfg(unix)]
    {
        unix::install(
            &launcher_script(program),
            Path::new(SYSTEM_FOLDER),
            home_folder_on_path(
                crate::home_dir().as_deref(),
                std::env::var_os("PATH").as_deref(),
            ),
            &unix::as_administrator,
        )
    }
    #[cfg(not(unix))]
    {
        Err(Error::Failed(
            "the command is installed on macOS".to_owned(),
        ))
    }
}

/// Removes the launchers this module wrote, and says which it removed: none when there is
/// nothing to remove.
pub fn uninstall() -> Result<Vec<PathBuf>, Error> {
    #[cfg(unix)]
    {
        let mut places = vec![Path::new(SYSTEM_FOLDER).to_path_buf()];
        places.extend(crate::home_dir().map(|home| home.join(".local").join("bin")));
        unix::uninstall(&places, &unix::as_administrator)
    }
    #[cfg(not(unix))]
    {
        Ok(Vec::new())
    }
}

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io::{self, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::{COMMAND, Error, administrator_arguments, is_launcher, shell_word};

    /// Runs `command` in a shell as an administrator.
    pub(super) fn as_administrator(command: &str) -> Result<(), Error> {
        let output = Command::new("/usr/bin/osascript")
            .args(administrator_arguments(command))
            .output()?;
        if output.status.success() {
            return Ok(());
        }
        let said = String::from_utf8_lossy(&output.stderr);
        // The system numbers the answer of a cancelled window -128.
        if said.contains("-128") || said.contains("User canceled") {
            return Err(Error::Cancelled);
        }
        Err(Error::Failed(said.trim().to_owned()))
    }

    /// Writes `script`, as a program anyone may run, to `file`.
    fn write_program(file: &Path, script: &str) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Replaced as a whole, so a copy already running is not changed under its feet.
        drop(fs::remove_file(file));
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(file)?
            .write_all(script.as_bytes())
    }

    /// Whether `file` is a launcher of this module's, which is the only `vireo` it replaces.
    fn ours(file: &Path) -> bool {
        fs::read_to_string(file).is_ok_and(|text| is_launcher(&text))
    }

    /// Installs `script` as `vireo` in `system`, else in `home` when there is one, else in
    /// `system` through `administrator`.
    pub(super) fn install(
        script: &str,
        system: &Path,
        home: Option<PathBuf>,
        administrator: &dyn Fn(&str) -> Result<(), Error>,
    ) -> Result<PathBuf, Error> {
        let system_file = system.join(COMMAND);
        let places =
            std::iter::once(system_file.clone()).chain(home.map(|folder| folder.join(COMMAND)));
        // A `vireo` of another program's is never written over.
        let (usable, foreign): (Vec<_>, Vec<_>) =
            places.partition(|file| !file.exists() || ours(file));
        for file in &usable {
            if write_program(file, script).is_ok() {
                return Ok(file.clone());
            }
        }
        if foreign.contains(&system_file) {
            return Err(Error::Failed(format!(
                "{} is another program's; Vireo leaves it alone",
                system_file.display()
            )));
        }
        // Neither place is the person's to write to.
        let staged = std::env::temp_dir().join(format!("vireo-command-{}", std::process::id()));
        write_program(&staged, script)?;
        let command = format!(
            "/bin/mkdir -p {folder} && /bin/cp {staged} {file} && /bin/chmod 755 {file}",
            folder = shell_word(&system.to_string_lossy()),
            staged = shell_word(&staged.to_string_lossy()),
            file = shell_word(&system_file.to_string_lossy()),
        );
        let result = administrator(&command);
        drop(fs::remove_file(&staged));
        result.map(|()| system_file)
    }

    /// Removes the `vireo` of this module's in each of `folders`, through `administrator` where
    /// the person may not.
    pub(super) fn uninstall(
        folders: &[PathBuf],
        administrator: &dyn Fn(&str) -> Result<(), Error>,
    ) -> Result<Vec<PathBuf>, Error> {
        let mut removed = Vec::new();
        for file in folders.iter().map(|folder| folder.join(COMMAND)) {
            if !ours(&file) {
                continue;
            }
            match fs::remove_file(&file) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                    administrator(&format!(
                        "/bin/rm -f {}",
                        shell_word(&file.to_string_lossy())
                    ))?;
                }
                Err(err) => return Err(err.into()),
            }
            removed.push(file);
        }
        Ok(removed)
    }

    #[cfg(test)]
    mod tests {
        use std::cell::RefCell;
        use std::os::unix::fs::PermissionsExt as _;

        use super::*;
        use crate::shell_command::launcher_script;

        fn script() -> String {
            launcher_script(Path::new("/Applications/Vireo.app/Contents/MacOS/vireo"))
        }

        fn no_administrator(_: &str) -> Result<(), Error> {
            panic!("no administrator was needed");
        }

        #[test]
        fn the_command_goes_to_the_system_folder_when_it_may_be_written() {
            let dir = tempfile::tempdir().expect("a folder");
            let system = dir.path().join("bin");
            let home = dir.path().join("home-bin");
            let file = install(&script(), &system, Some(home.clone()), &no_administrator)
                .expect("installed");
            assert_eq!(file, system.join("vireo"));
            assert_eq!(fs::read_to_string(&file).expect("a file"), script());
            let mode = fs::metadata(&file).expect("a file").permissions().mode();
            assert_eq!(mode & 0o777, 0o755);
            assert!(!home.exists());
        }

        #[test]
        fn a_folder_of_the_person_on_the_path_is_next() {
            let dir = tempfile::tempdir().expect("a folder");
            // A file where the system folder should be: nothing can be made in it.
            let system = dir.path().join("not-a-folder");
            fs::write(&system, b"").expect("a file");
            let home = dir.path().join("home").join(".local").join("bin");
            let file = install(&script(), &system, Some(home.clone()), &no_administrator)
                .expect("installed");
            assert_eq!(file, home.join("vireo"));
            assert!(is_launcher(&fs::read_to_string(&file).expect("a file")));
        }

        #[test]
        fn an_administrator_is_asked_only_when_nothing_else_can_be_written() {
            let dir = tempfile::tempdir().expect("a folder");
            let system = dir.path().join("not-a-folder");
            fs::write(&system, b"").expect("a file");
            let asked = RefCell::new(Vec::new());
            let file = install(&script(), &system, None, &|command| {
                asked.borrow_mut().push(command.to_owned());
                Ok(())
            })
            .expect("installed");
            assert_eq!(file, system.join("vireo"));
            let asked = asked.into_inner();
            assert_eq!(asked.len(), 1);
            assert!(asked[0].contains("/bin/cp "), "{}", asked[0]);
            assert!(asked[0].contains("/bin/chmod 755 "), "{}", asked[0]);
            assert!(asked[0].contains(&system.to_string_lossy().into_owned()));
            // What was staged for the copy is gone again.
            let staged = std::env::temp_dir().join(format!("vireo-command-{}", std::process::id()));
            assert!(!staged.exists());
        }

        #[test]
        fn a_cancelled_password_window_is_not_a_failure() {
            let dir = tempfile::tempdir().expect("a folder");
            let system = dir.path().join("not-a-folder");
            fs::write(&system, b"").expect("a file");
            let result = install(&script(), &system, None, &|_| Err(Error::Cancelled));
            assert_eq!(result, Err(Error::Cancelled));
        }

        #[test]
        fn another_programs_vireo_is_left_alone() {
            let dir = tempfile::tempdir().expect("a folder");
            let file = dir.path().join("vireo");
            fs::write(&file, "#!/bin/sh\necho mine\n").expect("a file");
            let result = install(&script(), dir.path(), None, &no_administrator);
            assert!(matches!(result, Err(Error::Failed(_))));
            assert_eq!(
                fs::read_to_string(&file).expect("a file"),
                "#!/bin/sh\necho mine\n"
            );
            let removed = uninstall(&[dir.path().to_path_buf()], &no_administrator).expect("ok");
            assert_eq!(removed, Vec::<PathBuf>::new());
            assert!(file.exists());
        }

        #[test]
        fn an_installed_command_is_replaced_and_removed() {
            let dir = tempfile::tempdir().expect("a folder");
            let older = launcher_script(Path::new("/Old/Vireo.app/Contents/MacOS/vireo"));
            install(&older, dir.path(), None, &no_administrator).expect("installed");
            let file = install(&script(), dir.path(), None, &no_administrator).expect("again");
            assert_eq!(fs::read_to_string(&file).expect("a file"), script());
            let other = dir.path().join("elsewhere");
            let removed =
                uninstall(&[other, dir.path().to_path_buf()], &no_administrator).expect("removed");
            assert_eq!(removed, std::slice::from_ref(&file));
            assert!(!file.exists());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_for_the_shell_keeps_every_character() {
        assert_eq!(
            shell_word("/Applications/Vireo.app"),
            "'/Applications/Vireo.app'"
        );
        assert_eq!(shell_word("it's $HOME"), r"'it'\''s $HOME'");
    }

    #[test]
    fn a_string_of_applescript_cannot_be_ended_early() {
        assert_eq!(
            applescript_string(r#"say "hi" \ now"#),
            r#""say \"hi\" \\ now""#
        );
    }

    #[test]
    fn the_launcher_names_the_program_by_its_whole_path() {
        let script = launcher_script(Path::new("/Applications/Vireo.app/Contents/MacOS/vireo"));
        assert!(script.starts_with("#!/bin/sh\n"));
        assert!(script.contains("program='/Applications/Vireo.app/Contents/MacOS/vireo'\n"));
        assert!(script.contains("exec \"$program\" \"$@\"\n"));
        assert!(script.contains("exec open -a Vireo \"$@\"\n"));
        assert!(!script.contains('\r'));
        assert!(is_launcher(&script));
    }

    #[test]
    fn a_path_with_a_quote_in_it_stays_one_word() {
        let script = launcher_script(Path::new("/Users/o'neil/Vireo.app/Contents/MacOS/vireo"));
        assert!(script.contains(r"program='/Users/o'\''neil/Vireo.app/Contents/MacOS/vireo'"));
    }

    #[test]
    fn only_a_launcher_of_this_modules_is_recognised() {
        assert!(!is_launcher("#!/bin/sh\nexec something-else\n"));
        assert!(!is_launcher(""));
        assert!(!is_launcher("# Installed by Vireo\n"));
    }

    #[test]
    fn the_home_folder_counts_only_when_the_path_lists_it() {
        let home = Path::new("/Users/ada");
        let listed = std::env::join_paths(["/usr/bin", "/Users/ada/.local/bin"]).expect("a path");
        let unlisted = std::env::join_paths(["/usr/bin", "/Users/ada/bin"]).expect("a path");
        assert_eq!(
            home_folder_on_path(Some(home), Some(&listed)),
            Some(PathBuf::from("/Users/ada/.local/bin"))
        );
        assert_eq!(home_folder_on_path(Some(home), Some(&unlisted)), None);
        assert_eq!(home_folder_on_path(None, Some(&listed)), None);
        assert_eq!(home_folder_on_path(Some(home), None), None);
    }

    #[test]
    fn the_administrator_runs_the_command_through_applescript() {
        let args = administrator_arguments("/bin/rm -f '/usr/local/bin/vireo'");
        assert_eq!(args[0], "-e");
        assert_eq!(
            args[1],
            r#"do shell script "/bin/rm -f '/usr/local/bin/vireo'" with administrator privileges"#
        );
    }

    #[test]
    fn a_bundle_run_from_where_it_was_downloaded_is_refused() {
        assert!(check_program(Path::new("/Applications/Vireo.app/Contents/MacOS/vireo")).is_ok());
        let moved = Path::new(
            "/private/var/folders/x/AppTranslocation/ABC/d/Vireo.app/Contents/MacOS/vireo",
        );
        let Err(Error::Failed(message)) = check_program(moved) else {
            panic!("refused");
        };
        assert!(message.contains("Applications"));
    }
}
