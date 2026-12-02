//! The environment a program starts with. On macOS an application started from Finder, the Dock
//! or Spotlight is not started by a shell: it gets the `PATH` of the system (`/usr/bin:/bin:...`)
//! and not the one the person's profile builds, so the tools they installed (`cargo`, `node`,
//! Homebrew's programs, a language server in `~/.cargo/bin`) would not be found by anything Vireo
//! starts. [`adopt_login_path`] asks the login shell for its `PATH` and starts the program again
//! with it, once.

#[cfg(any(target_os = "macos", test))]
use std::env;
#[cfg(any(target_os = "macos", test))]
use std::ffi::OsString;
#[cfg(any(target_os = "macos", test))]
use std::path::PathBuf;

/// What the second start of the program carries, so that it does not look for the path again.
#[cfg(target_os = "macos")]
const ADOPTED_VAR: &str = "VIREO_LOGIN_PATH_ADOPTED";

/// The words the shell's answer is written between, which lets what a profile prints on its own
/// be told from the answer.
#[cfg(any(target_os = "macos", test))]
const MARK: &str = "__VIREO_PATH__";

/// The `PATH` of the login shell, put in place of the one this program started with, by starting
/// the program again; only on macOS, and only when the program was not started by a shell, whose
/// `PATH` is the person's already. Costs the time the shell takes to start, as much as a terminal
/// of the person's would. Whatever goes wrong leaves the program running with the `PATH` it has.
pub fn adopt_login_path() {
    #[cfg(target_os = "macos")]
    macos::adopt();
}

/// The `PATH` that follows from the one `login` found and the one the program has: the entries of
/// the login shell first, since they are the person's, then those of the program that the
/// login shell does not have. `None` when it comes to what the program has.
#[cfg(any(target_os = "macos", test))]
fn merged(login: &OsString, current: Option<&OsString>) -> Option<OsString> {
    let mut seen: Vec<PathBuf> = Vec::new();
    let entries = env::split_paths(login).chain(current.into_iter().flat_map(env::split_paths));
    for entry in entries {
        if !entry.as_os_str().is_empty() && !seen.contains(&entry) {
            seen.push(entry);
        }
    }
    let joined = env::join_paths(seen).ok()?;
    (current != Some(&joined)).then_some(joined)
}

/// The `PATH` in the answer of a shell asked to print it between [`MARK`]s, whatever else a
/// profile printed around it.
#[cfg(any(target_os = "macos", test))]
fn path_in(answer: &str) -> Option<&str> {
    let after = answer.rsplit_once(MARK)?.0;
    let path = after.rsplit_once(MARK)?.1;
    (!path.is_empty() && !path.contains('\n')).then_some(path)
}

#[cfg(target_os = "macos")]
mod macos {
    use std::io::Read as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use std::ffi::OsString;

    use super::{ADOPTED_VAR, MARK, env, merged, path_in};

    /// How long a login shell may take to answer. A profile that waits for a person never will.
    const PATIENCE: Duration = Duration::from_secs(3);

    pub(super) fn adopt() {
        // A shell starts the program with the `PATH` of the person; so does the second start.
        if env::var_os("SHLVL").is_some() || env::var_os(ADOPTED_VAR).is_some() {
            return;
        }
        let Some(login) = login_path() else {
            return;
        };
        let current = env::var_os("PATH");
        let Some(path) = merged(&OsString::from(login), current.as_ref()) else {
            return;
        };
        let Ok(exe) = env::current_exe() else {
            return;
        };
        // Only returns when the program could not be started again, and goes on as it was.
        let error = Command::new(exe)
            .args(env::args_os().skip(1))
            .env("PATH", path)
            .env(ADOPTED_VAR, "1")
            .exec();
        tracing::warn!("could not start again with the login path: {error}");
    }

    /// What the login shell of the person says its `PATH` is. The shell is interactive as well,
    /// since the `PATH` is often made in the file only an interactive shell reads.
    fn login_path() -> Option<String> {
        let shell = env::var_os("SHELL")
            .filter(|shell| !shell.is_empty())
            .unwrap_or_else(|| "/bin/zsh".into());
        let mut child = Command::new(shell)
            .args(["-i", "-l", "-c"])
            .arg(format!("printf '{MARK}%s{MARK}' \"$PATH\""))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) | Err(_) => return None,
                Ok(None) if started.elapsed() > PATIENCE => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        let mut answer = String::new();
        child.stdout.take()?.read_to_string(&mut answer).ok()?;
        path_in(&answer).map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(text: &str) -> OsString {
        OsString::from(text)
    }

    #[test]
    fn the_path_is_what_stands_between_the_marks() {
        assert_eq!(path_in("__VIREO_PATH__/a:/b__VIREO_PATH__"), Some("/a:/b"));
        // What a profile prints before and after, and an earlier answer, are left out.
        assert_eq!(
            path_in("Welcome\n__VIREO_PATH__/old__VIREO_PATH____VIREO_PATH__/a__VIREO_PATH__bye\n"),
            Some("/a")
        );
        assert_eq!(path_in("nothing here"), None);
        assert_eq!(path_in("__VIREO_PATH____VIREO_PATH__"), None);
        assert_eq!(path_in("__VIREO_PATH__/a"), None);
    }

    #[test]
    fn the_login_entries_lead_and_the_program_s_own_follow_without_repeats() {
        let login = os(&env::join_paths(["/opt/bin", "/usr/bin"])
            .expect("paths")
            .to_string_lossy());
        let current = os(&env::join_paths(["/usr/bin", "/bin"])
            .expect("paths")
            .to_string_lossy());
        let merged = merged(&login, Some(&current)).expect("a change");
        let entries: Vec<PathBuf> = env::split_paths(&merged).collect();
        assert_eq!(
            entries,
            [
                PathBuf::from("/opt/bin"),
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin")
            ]
        );
    }

    #[test]
    fn nothing_changes_when_the_program_has_the_path_already() {
        let same = os(&env::join_paths(["/usr/bin", "/bin"])
            .expect("paths")
            .to_string_lossy());
        assert_eq!(merged(&same, Some(&same)), None);
        // And an empty entry, which means the working folder, is not kept.
        let with_empty = os(&env::join_paths(["/usr/bin", "", "/bin"])
            .expect("paths")
            .to_string_lossy());
        assert_eq!(merged(&with_empty, Some(&same)), None);
    }

    #[test]
    fn a_program_without_a_path_takes_the_login_one() {
        let login = os(&env::join_paths(["/opt/bin", "/usr/bin"])
            .expect("paths")
            .to_string_lossy());
        assert_eq!(merged(&login, None), Some(login));
    }
}
