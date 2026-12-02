//! Which Rust toolchain a language server runs on in a folder that is not trusted.
//!
//! The `rustup` commands that sit first on the path, `cargo`, `rustc`, `rustfmt` and
//! `rust-analyzer` among them, run the toolchain a folder asks for: a `rust-toolchain.toml`
//! names one, and it may name it by a path, which is a program of the project. So a server
//! started in a folder the user has not trusted is told the toolchain to run on, the one the
//! user chose as the default, and that wins over what the folder says.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How long `rustup` gets to answer.
const ASK_LIMIT: Duration = Duration::from_secs(3);

/// How long an answer is kept: the default can be changed while Vireo runs, but it rarely is.
const KEPT_FOR: Duration = Duration::from_secs(120);

/// What is known of the toolchain a server is to run on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Toolchain {
    /// Nothing to pin: there is no `rustup` to pick a toolchain, or the environment names one
    /// already, which wins over a folder's files.
    Unmanaged,
    /// The toolchain the user chose as the default, by the name `rustup` knows it by.
    Default(String),
    /// There is a `rustup` but it did not say which toolchain is the default.
    Unknown,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The toolchain to run on, from the user's own choice. The answer is kept for a while, since
/// asking starts a process.
#[must_use]
pub fn user_default(home: Option<&Path>) -> Toolchain {
    static KEPT: Mutex<Option<(Instant, Toolchain)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((at, toolchain)) = kept.as_ref()
        && at.elapsed() < KEPT_FOR
    {
        return toolchain.clone();
    }
    let toolchain = decide(
        std::env::var_os("RUSTUP_TOOLCHAIN").is_some(),
        which::which("rustup").ok(),
        |rustup| ask(rustup, home),
    );
    *kept = Some((Instant::now(), toolchain.clone()));
    toolchain
}

/// The toolchain to run on, given whether the environment names one, where `rustup` is, and
/// what it says when asked.
fn decide(
    named_by_environment: bool,
    rustup: Option<PathBuf>,
    ask: impl FnOnce(&Path) -> Option<String>,
) -> Toolchain {
    if named_by_environment {
        return Toolchain::Unmanaged;
    }
    match rustup {
        None => Toolchain::Unmanaged,
        Some(rustup) => ask(&rustup).map_or(Toolchain::Unknown, Toolchain::Default),
    }
}

/// The default toolchain `rustup` reports, asked from `home` with no toolchain in the
/// environment so that nothing but the user's own choice answers.
fn ask(rustup: &Path, home: Option<&Path>) -> Option<String> {
    let mut command = Command::new(rustup);
    command
        .arg("default")
        .env_remove("RUSTUP_TOOLCHAIN")
        .current_dir(home.map_or_else(std::env::temp_dir, Path::to_path_buf))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(None) if started.elapsed() < ASK_LIMIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            _ => return None,
        }
    }
    let mut printed = String::new();
    child.stdout.take()?.read_to_string(&mut printed).ok()?;
    parse_default(&printed)
}

/// The name of the toolchain in what `rustup default` prints, which is
/// `stable-x86_64-pc-windows-msvc (default)`; `None` for anything else, as when no default is
/// configured.
fn parse_default(printed: &str) -> Option<String> {
    let line = printed.lines().find(|line| !line.trim().is_empty())?;
    let (name, rest) = line.trim().split_once(char::is_whitespace)?;
    let valid = name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    (valid && rest.trim() == "(default)").then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_name_before_the_marker() {
        assert_eq!(
            parse_default("stable-x86_64-pc-windows-msvc (default)\n").as_deref(),
            Some("stable-x86_64-pc-windows-msvc")
        );
        assert_eq!(
            parse_default("\n1.99.1-x86_64-unknown-linux-gnu (default)\r\n").as_deref(),
            Some("1.99.1-x86_64-unknown-linux-gnu")
        );
        assert_eq!(
            parse_default("nightly (default)").as_deref(),
            Some("nightly")
        );
    }

    #[test]
    fn what_says_no_default_gives_none() {
        for printed in [
            "",
            "no default toolchain is configured\n",
            "stable-x86_64-pc-windows-msvc\n",
            "my toolchain (default)\n",
            "../evil (default)\n",
        ] {
            assert_eq!(parse_default(printed), None, "{printed:?}");
        }
    }

    #[test]
    fn a_toolchain_the_environment_names_is_left_to_it() {
        let asked = |_: &Path| -> Option<String> { panic!("rustup is not asked") };
        assert_eq!(
            decide(true, Some(PathBuf::from("rustup")), asked),
            Toolchain::Unmanaged
        );
    }

    #[test]
    fn without_rustup_there_is_no_toolchain_for_a_folder_to_choose() {
        let asked = |_: &Path| -> Option<String> { panic!("there is nobody to ask") };
        assert_eq!(decide(false, None, asked), Toolchain::Unmanaged);
    }

    #[test]
    fn rustup_that_does_not_say_leaves_the_toolchain_unknown() {
        assert_eq!(
            decide(false, Some(PathBuf::from("rustup")), |_| None),
            Toolchain::Unknown
        );
        assert_eq!(
            decide(false, Some(PathBuf::from("rustup")), |_| Some(
                "stable".to_owned()
            )),
            Toolchain::Default("stable".to_owned())
        );
    }

    #[test]
    fn the_real_rustup_names_its_default() {
        let Ok(rustup) = which::which("rustup") else {
            return;
        };
        // A machine may have no default configured; one that does names it.
        if let Some(name) = ask(&rustup, None) {
            assert!(
                !name.is_empty() && !name.contains(char::is_whitespace),
                "{name}"
            );
        }
    }
}
