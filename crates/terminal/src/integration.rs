//! Starting a shell so that it marks where its commands and their output are.
//!
//! PowerShell, bash, zsh and fish are started with a script that runs after the user's own
//! startup files and wraps the prompt they set up; see [`marks`](crate::marks) for what it
//! prints. The scripts are given to the shell the way each takes a file of its own: PowerShell the
//! text of it on its command line, bash `--rcfile`, zsh a `ZDOTDIR` of files that read the
//! user's, fish `--init-command`. Anything else, and a shell started with arguments that would
//! clash, is left as it is.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use crate::options::PromptStyle;

const POWERSHELL: &str = include_str!("integration/powershell.ps1");
const BASH: &str = include_str!("integration/bash.sh");
const ZSH_ENV: &str = include_str!("integration/zshenv.zsh");
const ZSH_PROFILE: &str = include_str!("integration/zprofile.zsh");
const ZSH_RC: &str = include_str!("integration/zshrc.zsh");
const FISH: &str = include_str!("integration/fish.fish");

/// The variable that gives a shell the nonce of its marks.
const NONCE_VAR: &str = "VIREO_MARK_NONCE";

/// The shells that have a script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    PowerShell,
    Bash,
    Zsh,
    Fish,
}

impl Dialect {
    /// The shell the program at `path` is, if it is one with a script.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let name = path.file_stem()?.to_string_lossy().to_lowercase();
        match name.as_str() {
            "pwsh" | "powershell" | "pwsh-preview" => Some(Self::PowerShell),
            "bash" => Some(Self::Bash),
            "zsh" => Some(Self::Zsh),
            "fish" => Some(Self::Fish),
            _ => None,
        }
    }
}

/// How to start a shell so that it prints the marks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Setup {
    /// The arguments of the shell, those it was to get with what the script needs.
    pub args: Vec<String>,
    /// What to add to its environment.
    pub env: Vec<(String, String)>,
}

/// Arguments that run something in place of an interactive shell, or that replace the startup
/// files the script is read from.
fn clashes(dialect: Dialect, args: &[String]) -> bool {
    let words: &[&str] = match dialect {
        Dialect::PowerShell => &[
            "-command",
            "-c",
            "-file",
            "-f",
            "-encodedcommand",
            "-e",
            "-ec",
            "-noexit",
            "-interactive",
        ],
        Dialect::Bash => &["-c", "--rcfile", "--init-file", "--posix", "--noediting"],
        Dialect::Zsh => &["-c", "-f", "--no-rcs"],
        Dialect::Fish => &["-c", "--command", "-C", "--init-command", "--no-config"],
    };
    args.iter().any(|arg| {
        let arg = arg.to_lowercase();
        words.iter().any(|word| {
            arg == *word
                || arg
                    .strip_prefix(word)
                    .is_some_and(|rest| rest.starts_with('='))
        })
    })
}

/// The arguments and environment that make the shell `dialect` print the marks, given the
/// `args` it would be started with, or `None` when it cannot be done. `home` is where the
/// scripts that the shell reads from a file are kept, and `nonce` what the scripts end the marks that
/// carry text with (see [`marks`](crate::marks)).
pub(crate) fn prepare(
    dialect: Dialect,
    args: &[String],
    prompt: PromptStyle,
    home: &Path,
    user_zdotdir: Option<OsString>,
    nonce: &str,
) -> Option<Setup> {
    if clashes(dialect, args) {
        return None;
    }
    let mut env = vec![
        ("VIREO_PROMPT".to_owned(), prompt.name().to_owned()),
        ("VIREO_SHELL_INTEGRATION".to_owned(), "1".to_owned()),
        (NONCE_VAR.to_owned(), nonce.to_owned()),
    ];
    let mut args = args.to_vec();
    match dialect {
        Dialect::PowerShell => {
            args.extend([
                "-NoExit".to_owned(),
                "-EncodedCommand".to_owned(),
                encoded_command(POWERSHELL),
            ]);
        }
        Dialect::Bash => {
            let script = install(home, &[("bash.sh", BASH)])
                .map_err(|error| tracing::warn!("cannot write the shell integration: {error}"))
                .ok()?
                .join("bash.sh");
            // A login shell reads its profile in place of the script, which then does it.
            let login = args.iter().any(|arg| arg == "-l" || arg == "--login");
            args.retain(|arg| arg != "-l" && arg != "--login");
            if login {
                env.push(("VIREO_BASH_LOGIN".to_owned(), "1".to_owned()));
            }
            args.extend(["--rcfile".to_owned(), script.to_string_lossy().into_owned()]);
        }
        Dialect::Zsh => {
            let dir = install(
                home,
                &[
                    ("zsh/.zshenv", ZSH_ENV),
                    ("zsh/.zprofile", ZSH_PROFILE),
                    ("zsh/.zshrc", ZSH_RC),
                ],
            )
            .map_err(|error| tracing::warn!("cannot write the shell integration: {error}"))
            .ok()?
            .join("zsh");
            env.push(("ZDOTDIR".to_owned(), dir.to_string_lossy().into_owned()));
            env.push((
                "VIREO_USER_ZDOTDIR".to_owned(),
                user_zdotdir
                    .map(|dir| dir.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ));
        }
        Dialect::Fish => {
            let script = install(home, &[("vireo.fish", FISH)])
                .map_err(|error| tracing::warn!("cannot write the shell integration: {error}"))
                .ok()?
                .join("vireo.fish");
            let path = script
                .to_string_lossy()
                .replace('\\', "\\\\")
                .replace('\'', "\\'");
            args.extend(["--init-command".to_owned(), format!("source '{path}'")]);
        }
    }
    Some(Setup { args, env })
}

/// The folder the scripts are kept in, which a version of Vireo has to itself. The shell runs what
/// is there, so it is a folder of the person alone (see [`install`]).
pub(crate) fn home() -> PathBuf {
    vireo_platform::private::user_dir(concat!("shell-integration-", env!("CARGO_PKG_VERSION")))
}

/// A word that only the shell this terminal starts knows: it ends the marks that carry text, so
/// that output of a program cannot pass for them.
pub(crate) fn new_nonce() -> Option<String> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    }))
}

/// Writes `files`, relative to `dir`, unless they are there already, and returns `dir`. A folder
/// that is not the person's own is an error: another user of the machine could have made it first,
/// and the shell would run what they put in it.
fn install(dir: &Path, files: &[(&str, &str)]) -> io::Result<PathBuf> {
    vireo_platform::private::make_private_dir(dir)?;
    for (name, text) in files {
        let path = dir.join(name);
        if fs::read_to_string(&path).is_ok_and(|found| found == *text) {
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        // Written aside and moved in place, so that a shell starting at the same moment reads
        // all of it or the one before.
        let aside = path.with_extension(format!("{}.part", std::process::id()));
        let mut file = fs::File::create(&aside)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&aside, &path)?;
    }
    Ok(dir.to_path_buf())
}

/// `script` as PowerShell takes it with `-EncodedCommand`: Base64 of its UTF-16 text. That is run
/// whatever the policy for scripts is, which a file is not.
fn encoded_command(script: &str) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script
        .replace("\r\n", "\n")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = u32::from(chunk[0]) << 16
            | u32::from(chunk.get(1).copied().unwrap_or(0)) << 8
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for step in 0..4 {
            if step <= chunk.len() {
                out.push(char::from(DIGITS[(word >> (18 - 6 * step) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONCE: &str = "n0nce";

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    fn setup(dialect: Dialect, list: &[&str], dir: &Path) -> Setup {
        prepare(dialect, &args(list), PromptStyle::Minimal, dir, None, NONCE).expect("a setup")
    }

    fn env_of<'a>(setup: &'a Setup, name: &str) -> Option<&'a str> {
        setup
            .env
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    #[test]
    fn shells_are_told_by_their_program() {
        for (path, dialect) in [
            ("pwsh", Dialect::PowerShell),
            ("PowerShell.EXE", Dialect::PowerShell),
            ("/usr/bin/bash", Dialect::Bash),
            ("/bin/zsh", Dialect::Zsh),
            ("/usr/local/bin/fish", Dialect::Fish),
        ] {
            assert_eq!(Dialect::of(Path::new(path)), Some(dialect), "{path}");
        }
        for path in ["cmd.exe", "/bin/sh", "/usr/bin/nu", "/bin/dash", ""] {
            assert_eq!(Dialect::of(Path::new(path)), None, "{path}");
        }
    }

    // A backslash separates the folders of a path on Windows only; on Unix it is a letter.
    #[cfg(windows)]
    #[test]
    fn a_windows_path_tells_its_shell() {
        let path = r"C:\Windows\System32\WindowsPowerShell\v1.0\PowerShell.EXE";
        assert_eq!(Dialect::of(Path::new(path)), Some(Dialect::PowerShell));
    }

    #[test]
    fn powershell_gets_its_script_as_an_encoded_command_after_its_own_arguments() {
        let dir = tempfile::tempdir().expect("tempdir");

        let setup = setup(Dialect::PowerShell, &["-NoLogo"], dir.path());

        assert_eq!(&setup.args[..2], ["-NoLogo", "-NoExit"]);
        assert_eq!(setup.args[2], "-EncodedCommand");
        assert_eq!(setup.args.len(), 4);
        assert_eq!(env_of(&setup, "VIREO_PROMPT"), Some("minimal"));
        assert_eq!(env_of(&setup, "VIREO_SHELL_INTEGRATION"), Some("1"));
        // Nothing is written for it.
        assert_eq!(fs::read_dir(dir.path()).expect("read").count(), 0);
    }

    #[test]
    fn the_encoding_is_base64_of_utf16() {
        // "ab" is 61 00 62 00.
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        assert_eq!(encoded_command("a"), "YQA=");
        assert_eq!(encoded_command(""), "");
        assert_eq!(encoded_command("\u{203a}"), "OiA=");
    }

    #[test]
    fn bash_reads_the_script_in_place_of_its_startup_files() {
        let dir = tempfile::tempdir().expect("tempdir");

        let setup = setup(Dialect::Bash, &[], dir.path());

        let script = dir.path().join("bash.sh");
        assert_eq!(setup.args, ["--rcfile", script.to_str().expect("utf-8")]);
        assert_eq!(fs::read_to_string(script).expect("script"), BASH);
        assert_eq!(env_of(&setup, "VIREO_BASH_LOGIN"), None);
    }

    #[test]
    fn a_login_bash_has_the_script_read_its_profile() {
        let dir = tempfile::tempdir().expect("tempdir");

        let setup = setup(Dialect::Bash, &["-l"], dir.path());

        assert!(!setup.args.contains(&"-l".to_owned()));
        assert_eq!(env_of(&setup, "VIREO_BASH_LOGIN"), Some("1"));
    }

    #[test]
    fn zsh_reads_its_files_from_a_directory_that_reads_the_users() {
        let dir = tempfile::tempdir().expect("tempdir");

        let setup = prepare(
            Dialect::Zsh,
            &args(&["-l"]),
            PromptStyle::Shell,
            dir.path(),
            Some(OsString::from("/home/dev/.config/zsh")),
            NONCE,
        )
        .expect("a setup");

        assert_eq!(setup.args, ["-l"]);
        let zdotdir = dir.path().join("zsh");
        assert_eq!(env_of(&setup, "ZDOTDIR"), zdotdir.to_str());
        assert_eq!(
            env_of(&setup, "VIREO_USER_ZDOTDIR"),
            Some("/home/dev/.config/zsh")
        );
        assert_eq!(env_of(&setup, "VIREO_PROMPT"), Some("shell"));
        assert_eq!(
            fs::read_to_string(zdotdir.join(".zshrc")).expect("zshrc"),
            ZSH_RC
        );
        assert_eq!(
            fs::read_to_string(zdotdir.join(".zshenv")).expect("zshenv"),
            ZSH_ENV
        );
        assert_eq!(
            fs::read_to_string(zdotdir.join(".zprofile")).expect("zprofile"),
            ZSH_PROFILE
        );
    }

    #[test]
    fn fish_sources_the_script_after_its_configuration() {
        let dir = tempfile::tempdir().expect("tempdir");

        let setup = setup(Dialect::Fish, &["--private"], dir.path());

        assert_eq!(&setup.args[..2], ["--private", "--init-command"]);
        assert!(setup.args[2].starts_with("source '"), "{:?}", setup.args);
        assert!(setup.args[2].contains("vireo.fish"));
        assert_eq!(
            fs::read_to_string(dir.path().join("vireo.fish")).expect("fish"),
            FISH
        );
    }

    #[test]
    fn arguments_that_run_something_else_leave_the_shell_alone() {
        let dir = tempfile::tempdir().expect("tempdir");
        for (dialect, list) in [
            (Dialect::PowerShell, vec!["-Command", "dir"]),
            (Dialect::PowerShell, vec!["-File", "x.ps1"]),
            (Dialect::PowerShell, vec!["-NoExit"]),
            (Dialect::Bash, vec!["-c", "ls"]),
            (Dialect::Bash, vec!["--rcfile", "x"]),
            (Dialect::Zsh, vec!["-c", "ls"]),
            (Dialect::Fish, vec!["-c", "ls"]),
            (Dialect::Fish, vec!["--command=ls"]),
        ] {
            let list: Vec<&str> = list;
            assert_eq!(
                prepare(
                    dialect,
                    &args(&list),
                    PromptStyle::Minimal,
                    dir.path(),
                    None,
                    NONCE
                ),
                None,
                "{dialect:?} {list:?}"
            );
        }
    }

    #[test]
    fn scripts_are_not_written_again_when_they_are_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = install(dir.path(), &[("a/x.sh", "one")]).expect("install");
        let written = fs::metadata(first.join("a/x.sh"))
            .expect("meta")
            .modified()
            .expect("time");

        install(dir.path(), &[("a/x.sh", "one")]).expect("install again");
        assert_eq!(
            fs::metadata(first.join("a/x.sh"))
                .expect("meta")
                .modified()
                .expect("time"),
            written
        );

        install(dir.path(), &[("a/x.sh", "two")]).expect("replace");
        assert_eq!(
            fs::read_to_string(first.join("a/x.sh")).expect("read"),
            "two"
        );
        // No half-written file stays behind.
        let names: Vec<_> = fs::read_dir(first.join("a"))
            .expect("read dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["x.sh"]);
    }

    #[test]
    fn every_script_marks_the_prompt_and_the_command() {
        for (name, text) in [
            ("powershell", POWERSHELL),
            ("bash", BASH),
            ("zsh", ZSH_RC),
            ("fish", FISH),
        ] {
            for mark in ["133;A", "133;B", "133;C", "133;D", "633;E", "633;P;Cwd="] {
                assert!(text.contains(mark), "{name} lacks {mark}");
            }
        }
    }

    #[test]
    fn every_script_ends_the_marks_that_carry_text_with_the_nonce_and_keeps_it_from_programs() {
        for (name, text) in [
            ("powershell", POWERSHELL),
            ("bash", BASH),
            ("zsh", ZSH_RC),
            ("fish", FISH),
        ] {
            assert!(
                text.contains("nonce") || text.contains("Nonce"),
                "{name} does not use the nonce"
            );
        }
        // The shells that read the variable once forget it, so that what they start does not
        // have it; zsh does that in the file it reads first.
        for (name, text) in [
            ("powershell", POWERSHELL),
            ("bash", BASH),
            ("zsh", ZSH_ENV),
            ("fish", FISH),
        ] {
            assert!(text.contains(NONCE_VAR), "{name} does not read {NONCE_VAR}");
        }
    }

    #[test]
    fn the_shell_is_given_the_nonce_and_a_new_one_is_made_each_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let setup = setup(Dialect::Bash, &[], dir.path());
        assert_eq!(env_of(&setup, NONCE_VAR), Some(NONCE));
        let (first, second) = (new_nonce().expect("a nonce"), new_nonce().expect("a nonce"));
        assert_ne!(first, second);
        assert_eq!(first.len(), 32);
    }

    #[cfg(unix)]
    #[test]
    fn scripts_are_not_kept_in_a_link_planted_in_their_place() {
        let dir = tempfile::tempdir().expect("tempdir");
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir(&elsewhere).expect("folder");
        let planted = dir.path().join("planted");
        std::os::unix::fs::symlink(&elsewhere, &planted).expect("link");

        assert!(install(&planted, &[("x.sh", "one")]).is_err());
        assert_eq!(fs::read_dir(&elsewhere).expect("read dir").count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_of_scripts_is_for_its_owner_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let folder = dir.path().join("scripts");
        install(&folder, &[("x.sh", "one")]).expect("install");
        let mode = fs::metadata(&folder).expect("folder").permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }
}
