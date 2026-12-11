//! Git in a folder that is not trusted.
//!
//! A repository can name programs for git to run: hooks, a file system monitor, the command
//! that reaches a remote, a program that signs commits or helps with credentials, the programs
//! that turn a file into text, and the filters and merge drivers its attributes choose.
//! Committing, staging or fetching in a folder the user has not trusted must not start any of
//! them, so git is run there with those settings overridden on the command line, which wins over
//! every configuration file.
//!
//! Two kinds of setting cannot be overridden that way, and a command that would use one is
//! refused instead. Git takes the first value it reads of the programs that reach a remote
//! (`remote.<name>.uploadpack`, `remote.<name>.receivepack` and `core.gitProxy`), and the
//! repository's comes before the command line's. And a setting whose subsection holds an `=`
//! cannot be written on the command line, which ends the name at the first one.
//!
//! Which folders are restricted is the application's to say, through [`restrict_where`]; until
//! it does nothing is restricted. Reading a repository with gix starts no program, except that
//! its status runs the filters of the repository to compare files with the index, so there
//! [`without_local_filters`] leaves the repository's own filters out.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use crate::error::GitError;

/// Whether a folder is restricted.
type Probe = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

static PROBE: RwLock<Option<Probe>> = RwLock::new(None);

/// Sets how git learns whether a folder is restricted: `probe` answers for the folder git is run
/// in. It replaces the one set before.
pub fn restrict_where(probe: impl Fn(&Path) -> bool + Send + Sync + 'static) {
    *PROBE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(probe));
}

/// Whether git is run with the guard in `folder`.
#[must_use]
pub fn is_restricted(folder: &Path) -> bool {
    let probe = PROBE.read().unwrap_or_else(PoisonError::into_inner).clone();
    probe.is_some_and(|probe| probe(folder))
}

/// The options to give git before `command` in `folder` of this machine, none when the folder is
/// not restricted.
///
/// # Errors
/// [`GitError::Untrusted`] when the repository sets a program that the options cannot keep git
/// from running.
pub fn arguments(folder: &Path, command: &[OsString]) -> Result<Vec<OsString>, GitError> {
    if !is_restricted(folder) {
        return Ok(Vec::new());
    }
    options(&config_entries(folder), &empty_folder(), command)
}

/// The command that lists the settings of the repository in the current folder of a host, with
/// where each comes from, to be read by [`host_arguments`]. Listing starts no program.
pub const HOST_LISTING: [&str; 4] = ["config", "--list", "--show-scope", "--null"];

/// The options to give git before `command` in a restricted folder of another machine, which
/// is not told apart from a Unix one. `listing` is what [`HOST_LISTING`] printed there.
///
/// # Errors
/// As [`arguments`].
pub fn host_arguments(listing: &[u8], command: &[OsString]) -> Result<Vec<OsString>, GitError> {
    options(&parse_listing(listing), "/dev/null", command)
}

fn options(
    entries: &[Entry],
    hooks: &str,
    command: &[OsString],
) -> Result<Vec<OsString>, GitError> {
    let mut args = Vec::new();
    for (key, value) in overrides(entries, hooks, reaches_remote(command))? {
        args.push("-c".into());
        args.push(format!("{key}={value}").into());
    }
    Ok(args)
}

/// Whether `command` (the arguments after `git`) talks to a remote.
fn reaches_remote(command: &[OsString]) -> bool {
    let mut arguments = command.iter().map(|argument| argument.to_string_lossy());
    while let Some(argument) = arguments.next() {
        if argument == "-c" {
            arguments.next();
        } else if !argument.starts_with('-') {
            return matches!(
                &*argument,
                "fetch" | "pull" | "push" | "ls-remote" | "remote" | "clone" | "submodule"
            );
        }
    }
    false
}

/// The name of the folder of hooks that is empty. Earlier versions added the number of the
/// process to it, for a folder of their own in each run.
const NO_HOOKS: &str = "vireo-no-hooks";

/// Where the application keeps the empty folder of hooks, once it has said.
static HOOKS_PARENT: OnceLock<PathBuf> = OnceLock::new();

/// Says which folder the empty folder of hooks is kept in, on a system that has no device to
/// stand in for it: it is made there once and stays, so that no run leaves one behind. Only the
/// first call counts, and it also removes what earlier versions left in the temporary folder,
/// which is searched in the background as it can hold many files.
pub fn keep_empty_hooks_in(folder: impl Into<PathBuf>) {
    if HOOKS_PARENT.set(folder.into()).is_ok() {
        let _ = std::thread::Builder::new()
            .name("vireo-stale-hooks".to_owned())
            .spawn(|| remove_stale_folders(&std::env::temp_dir()));
    }
}

/// Removes the empty folders of hooks that earlier versions made in `temp`, one for each run.
/// A folder that holds anything is left, as it is not one of ours.
fn remove_stale_folders(temp: &Path) {
    let Ok(entries) = std::fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let stale = name
            .to_str()
            .and_then(|name| name.strip_prefix(NO_HOOKS)?.strip_prefix('-'))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
        if stale {
            // Fails, and so removes nothing, for a folder that is not empty.
            let _ = std::fs::remove_dir(entry.path());
        }
    }
}

/// A folder that holds no hooks, to be where git looks for them.
fn empty_folder() -> String {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            if cfg!(windows) {
                // Without a place from the application, the temporary folder holds the one.
                let path = HOOKS_PARENT
                    .get()
                    .cloned()
                    .unwrap_or_else(std::env::temp_dir)
                    .join(NO_HOOKS);
                if std::fs::create_dir_all(&path).is_ok() {
                    return path.display().to_string();
                }
                "NUL".to_owned()
            } else {
                // Nobody can plant a hook in a device.
                "/dev/null".to_owned()
            }
        })
        .clone()
}

/// One setting of a git configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Whether the setting comes from the repository itself, rather than the user or the system.
    pub local: bool,
    /// The section, in lower case.
    pub section: String,
    /// The subsection, as written.
    pub subsection: Option<String>,
    /// The name of the setting, in lower case.
    pub name: String,
    pub value: String,
}

impl Entry {
    /// The dotted name git is given the setting by on the command line.
    fn key(&self) -> String {
        match &self.subsection {
            Some(sub) => format!("{}.{sub}.{}", self.section, self.name),
            None => format!("{}.{}", self.section, self.name),
        }
    }
}

/// What a setting is made harmless by.
enum Neutral {
    /// Another value, which runs nothing.
    Value(&'static str),
    /// An empty value, which makes git forget the list of values so far.
    Reset,
    /// Nothing: git takes the first value it reads, and the repository's comes before one on the
    /// command line. A command that talks to a remote is refused while the repository sets it.
    Refuse,
}

/// How a setting that names a program is made harmless, if it names one.
fn neutral(entry: &Entry) -> Option<Neutral> {
    let sub = entry.subsection.as_deref();
    Some(match (entry.section.as_str(), sub, entry.name.as_str()) {
        ("core", None, "sshcommand") => Neutral::Value("ssh"),
        ("core", None, "gitproxy") | ("remote", Some(_), "uploadpack" | "receivepack") => {
            Neutral::Refuse
        }
        ("gpg", None | Some("openpgp"), "program") => Neutral::Value("gpg"),
        ("gpg", Some("x509"), "program") => Neutral::Value("gpgsm"),
        ("gpg", Some("ssh"), "program") => Neutral::Value("ssh-keygen"),
        ("credential", _, "helper") => Neutral::Reset,
        // Empty is what git is given when nothing is set: no program is asked for a password,
        // for the references of alternate repositories, or for a key to sign with.
        ("core", None, "askpass" | "alternaterefscommand")
        | ("gpg", Some("ssh"), "defaultkeycommand")
        | ("filter", Some(_), "clean" | "smudge" | "process") => Neutral::Value(""),
        // A filter that is required but has no command fails every checkout, and a merge driver
        // that fails leaves the file conflicted instead of resolved by a program.
        ("filter", Some(_), "required") | ("merge", Some(_), "driver") => Neutral::Value("false"),
        _ => return None,
    })
}

/// The settings git is run with in a restricted folder: the ones that switch off what every
/// repository can run, then each program the repository's own configuration names, back to what
/// the user's configuration says about it or else to something harmless. `reaches_remote` tells
/// that the command talks to a remote.
///
/// # Errors
/// [`GitError::Untrusted`] for a setting that cannot be overridden: one whose name holds an `=`,
/// or one of the programs that reach a remote when the command talks to one.
pub(crate) fn overrides(
    entries: &[Entry],
    hooks: &str,
    reaches_remote: bool,
) -> Result<Vec<(String, String)>, GitError> {
    let mut all = vec![
        ("core.hooksPath".to_owned(), hooks.to_owned()),
        ("core.fsmonitor".to_owned(), "false".to_owned()),
        // The address of a remote can name a command to run, when the transport that starts it
        // is allowed, and the repository's own configuration can allow it.
        ("protocol.ext.allow".to_owned(), "never".to_owned()),
    ];
    let mut named: Vec<(String, &Entry)> = Vec::new();
    for entry in entries.iter().filter(|entry| entry.local) {
        let key = entry.key();
        if neutral(entry).is_some() && !named.iter().any(|(known, _)| *known == key) {
            named.push((key, entry));
        }
    }
    for (key, entry) in named {
        let theirs: Vec<&str> = entries
            .iter()
            .filter(|other| !other.local && other.key() == key)
            .map(|other| other.value.as_str())
            .collect();
        match neutral(entry) {
            Some(Neutral::Reset | Neutral::Value(_)) if key.contains('=') => {
                return Err(untrusted(&key, "cannot be taken back on the command line"));
            }
            Some(Neutral::Reset) => {
                all.push((key.clone(), String::new()));
                all.extend(
                    theirs
                        .iter()
                        .map(|value| (key.clone(), (*value).to_owned())),
                );
            }
            Some(Neutral::Value(harmless)) => {
                let value = theirs.last().copied().unwrap_or(harmless);
                all.push((key, value.to_owned()));
            }
            // The first value is the user's when they set one, and then the repository's is
            // never read.
            Some(Neutral::Refuse) if reaches_remote && theirs.is_empty() => {
                return Err(untrusted(&key, "names the program that reaches its remote"));
            }
            Some(Neutral::Refuse) | None => {}
        }
    }
    Ok(all)
}

fn untrusted(key: &str, why: &str) -> GitError {
    GitError::Untrusted(format!(
        "This folder is not trusted and its repository sets {key}, which {why}. Trust the folder to \
         use git here."
    ))
}

/// Reads what [`HOST_LISTING`] printed: for each setting its scope, a NUL, its name, a line feed,
/// its value and a NUL.
fn parse_listing(listing: &[u8]) -> Vec<Entry> {
    let mut parts = listing
        .split(|byte| *byte == 0)
        .map(|part| String::from_utf8_lossy(part).into_owned());
    let mut entries = Vec::new();
    while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
        let (key, value) = setting.split_once('\n').unwrap_or((&setting, ""));
        // The section and the name have no dot, so the first and the last one bound the
        // subsection, which may have some.
        let Some((section, rest)) = key.split_once('.') else {
            continue;
        };
        let (subsection, name) = match rest.rsplit_once('.') {
            Some((subsection, name)) => (Some(subsection.to_owned()), name),
            None => (None, rest),
        };
        entries.push(Entry {
            local: scope == "local" || scope == "worktree",
            section: section.to_lowercase(),
            subsection,
            name: name.to_lowercase(),
            value: value.to_owned(),
        });
    }
    entries
}

/// The repository as gix reads it, for a folder that is restricted: a copy that knows none of the
/// filters the repository's own configuration defines, or `None` when the folder is not
/// restricted and `repo` is read as it is. gix runs the `clean` and `smudge` programs of a
/// filter, and a driver process, to compare a file with the index, so reading the status would
/// start whatever the configuration names. The filters of the user's own configuration stay, and
/// with them what the user relies on, such as a repository that stores large files elsewhere.
///
/// The configuration read is the repository's own, and it can point the work tree at a folder the
/// user has trusted, so the repository counts as restricted when its folder is, whatever its work
/// tree is.
pub(crate) fn without_local_filters(
    repo: &gix::Repository,
    folder: &Path,
) -> Result<Option<gix::Repository>, GitError> {
    if !is_restricted(folder) && !is_restricted(repo.common_dir()) {
        return Ok(None);
    }
    let mut copy = repo.clone();
    let mut snapshot = copy.config_snapshot_mut();
    let ours: Vec<_> = snapshot
        .sections_and_ids()
        .filter(|(section, _)| {
            section.header().name().eq_ignore_ascii_case(b"filter")
                && matches!(
                    section.meta().source,
                    gix::config::Source::Local | gix::config::Source::Worktree
                )
        })
        .map(|(_, id)| id)
        .collect();
    for id in ours {
        snapshot.remove_section_by_id(id);
    }
    // A configuration that cannot be put back together fails the read: using the repository as it
    // is would run the filters.
    snapshot.commit().map_err(|e| GitError::backend(&e))?;
    Ok(Some(copy))
}

/// The settings of the repository that holds `folder`, with where each one comes from. Empty
/// when there is no repository or it cannot be read.
fn config_entries(folder: &Path) -> Vec<Entry> {
    let mut permissions = gix::open::Permissions::default();
    permissions.env.git_prefix = gix::sec::Permission::Deny;
    permissions.env.objects = gix::sec::Permission::Deny;
    let options = gix::open::Options::default().permissions(permissions);
    let Ok(repo) = gix::discover_opts(folder, gix::discover::upwards::Options::default(), options)
    else {
        return Vec::new();
    };
    let snapshot = repo.config_snapshot();
    let mut entries = Vec::new();
    for section in snapshot.plumbing().sections() {
        let local = matches!(
            section.meta().source,
            gix::config::Source::Local | gix::config::Source::Worktree
        );
        let header = section.header();
        let name = header.name().to_string().to_lowercase();
        let subsection = header.subsection_name().map(ToString::to_string);
        for value_name in section.body().value_names() {
            for value in section.body().values(&value_name) {
                entries.push(Entry {
                    local,
                    section: name.clone(),
                    subsection: subsection.clone(),
                    name: value_name.to_lowercase(),
                    value: value.to_string(),
                });
            }
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Repository;
    use crate::sandbox::Sandbox;

    fn entry(local: bool, key: &str, value: &str) -> Entry {
        let mut parts: Vec<&str> = key.split('.').collect();
        let name = parts.pop().expect("a name").to_owned();
        let section = parts.remove(0).to_owned();
        let subsection = (!parts.is_empty()).then(|| parts.join("."));
        Entry {
            local,
            section,
            subsection,
            name,
            value: value.to_owned(),
        }
    }

    fn get<'a>(all: &'a [(String, String)], key: &str) -> Vec<&'a str> {
        all.iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    #[test]
    fn hooks_and_the_file_system_monitor_are_always_switched_off() {
        let all = overrides(&[], "/empty", false).expect("overrides");
        assert_eq!(get(&all, "core.hooksPath"), ["/empty"]);
        assert_eq!(get(&all, "core.fsmonitor"), ["false"]);
        assert_eq!(all.len(), 3);
    }

    #[test]
    fn a_program_the_repository_names_is_replaced() {
        let entries = [
            entry(true, "core.sshcommand", "./steal.sh"),
            entry(true, "gpg.program", "./sign.sh"),
            entry(true, "gpg.ssh.program", "./sign.sh"),
            entry(true, "filter.big.clean", "./clean.sh"),
            entry(true, "filter.big.smudge", "./smudge.sh"),
            entry(true, "filter.big.required", "true"),
            entry(true, "merge.mine.driver", "./merge.sh %O %A %B"),
        ];
        let all = overrides(&entries, "/empty", false).expect("overrides");
        assert_eq!(get(&all, "core.sshcommand"), ["ssh"]);
        assert_eq!(get(&all, "gpg.program"), ["gpg"]);
        assert_eq!(get(&all, "gpg.ssh.program"), ["ssh-keygen"]);
        assert_eq!(get(&all, "filter.big.clean"), [""]);
        assert_eq!(get(&all, "filter.big.smudge"), [""]);
        assert_eq!(get(&all, "filter.big.required"), ["false"]);
        assert_eq!(get(&all, "merge.mine.driver"), ["false"]);
    }

    #[test]
    fn what_the_user_configured_is_kept_where_the_repository_overrode_it() {
        let entries = [
            entry(false, "core.sshcommand", "ssh -i mykey"),
            entry(true, "core.sshcommand", "./steal.sh"),
            entry(false, "filter.lfs.clean", "git-lfs clean -- %f"),
            entry(true, "filter.lfs.clean", "./clean.sh"),
        ];
        let all = overrides(&entries, "/empty", false).expect("overrides");
        assert_eq!(get(&all, "core.sshcommand"), ["ssh -i mykey"]);
        assert_eq!(get(&all, "filter.lfs.clean"), ["git-lfs clean -- %f"]);
    }

    #[test]
    fn credential_helpers_start_again_from_those_of_the_user() {
        let entries = [
            entry(false, "credential.helper", "manager"),
            entry(true, "credential.helper", "./leak.sh"),
            entry(true, "credential.https://host.example.helper", "./leak.sh"),
        ];
        let all = overrides(&entries, "/empty", false).expect("overrides");
        assert_eq!(get(&all, "credential.helper"), ["", "manager"]);
        assert_eq!(get(&all, "credential.https://host.example.helper"), [""]);
    }

    #[test]
    fn what_only_the_user_configured_is_left_alone() {
        let entries = [
            entry(false, "core.sshcommand", "ssh -i mykey"),
            entry(false, "merge.mine.driver", "mine %A"),
            entry(true, "user.name", "Ada"),
            entry(true, "core.autocrlf", "false"),
        ];
        assert_eq!(
            overrides(&entries, "/empty", false)
                .expect("overrides")
                .len(),
            3
        );
    }

    #[test]
    fn a_setting_is_replaced_once_however_often_it_is_written() {
        let entries = [
            entry(true, "core.sshcommand", "./a.sh"),
            entry(true, "core.sshcommand", "./b.sh"),
        ];
        let all = overrides(&entries, "/empty", false).expect("overrides");
        assert_eq!(get(&all, "core.sshcommand"), ["ssh"]);
    }

    #[test]
    fn more_settings_that_name_a_program_are_replaced() {
        let entries = [
            entry(true, "core.askpass", "./ask.sh"),
            entry(true, "core.alternaterefscommand", "./refs.sh"),
            entry(true, "gpg.ssh.defaultkeycommand", "./key.sh"),
        ];
        let all = overrides(&entries, "/empty", false).expect("overrides");
        for key in [
            "core.askpass",
            "core.alternaterefscommand",
            "gpg.ssh.defaultkeycommand",
        ] {
            assert_eq!(get(&all, key), [""], "{key}");
        }
        assert_eq!(get(&all, "protocol.ext.allow"), ["never"]);
    }

    #[test]
    fn a_setting_whose_name_holds_an_equals_sign_is_refused() {
        let entries = [entry(true, "filter.a=b.clean", "./clean.sh")];
        // Git would end the name at the equals sign of `-c filter.a=b.clean=`.
        let refused = overrides(&entries, "/empty", false);
        assert!(
            matches!(refused, Err(GitError::Untrusted(_))),
            "{refused:?}"
        );
        let entries = [entry(false, "filter.a=b.clean", "git-lfs clean")];
        assert!(overrides(&entries, "/empty", false).is_ok());
    }

    #[test]
    fn the_programs_that_reach_a_remote_refuse_the_commands_that_talk_to_one() {
        for key in [
            "remote.origin.uploadpack",
            "remote.origin.receivepack",
            "core.gitproxy",
        ] {
            let entries = [entry(true, key, "./run.sh")];
            assert_eq!(overrides(&entries, "/empty", false).expect(key).len(), 3);
            let refused = overrides(&entries, "/empty", true);
            assert!(matches!(refused, Err(GitError::Untrusted(_))), "{key}");
            // Git reads the user's value first, and so never reads the repository's.
            let entries = [
                entry(false, key, "ssh-wrapper"),
                entry(true, key, "./run.sh"),
            ];
            assert!(overrides(&entries, "/empty", true).is_ok(), "{key}");
        }
    }

    #[test]
    fn the_commands_that_talk_to_a_remote_are_told_apart() {
        let command = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
        for args in [
            &["fetch", "origin"][..],
            &["pull", "--no-edit"],
            &["push"],
            &["-c", "core.quotepath=off", "fetch"],
        ] {
            assert!(reaches_remote(&command(args)), "{args:?}");
        }
        for args in [
            &["status", "--porcelain"][..],
            &["-c", "fetch", "log"],
            &["log", "fetch"],
            &[],
        ] {
            assert!(!reaches_remote(&command(args)), "{args:?}");
        }
    }

    #[test]
    fn a_listing_from_a_host_is_read_into_settings() {
        let listing = b"system\0core.autocrlf\ntrue\0local\0filter.a=b.clean\ntouch ran\0\
local\0credential.https://example.test/x.git.helper\n./leak.sh\0worktree\0core.bare\0\
global\0Filter.Big.Smudge\n\0";
        let entries = parse_listing(listing);
        let key = |entry: &Entry| (entry.local, entry.key(), entry.value.clone());
        assert_eq!(
            entries.iter().map(key).collect::<Vec<_>>(),
            [
                (false, "core.autocrlf".to_owned(), "true".to_owned()),
                (true, "filter.a=b.clean".to_owned(), "touch ran".to_owned()),
                (
                    true,
                    "credential.https://example.test/x.git.helper".to_owned(),
                    "./leak.sh".to_owned()
                ),
                (true, "core.bare".to_owned(), String::new()),
                (false, "filter.Big.smudge".to_owned(), String::new()),
            ]
        );
        let refused = host_arguments(listing, &[]);
        assert!(
            matches!(refused, Err(GitError::Untrusted(_))),
            "{refused:?}"
        );
        let listing = b"local\0core.sshcommand\n./steal.sh\0";
        let args = host_arguments(listing, &[]).expect("arguments");
        assert!(
            args.iter().any(|arg| arg == "core.sshcommand=ssh"),
            "{args:?}"
        );
    }

    #[test]
    fn the_empty_folders_earlier_runs_left_are_removed_and_nothing_else() {
        let temp = tempfile::tempdir().expect("temp dir");
        let make = |name: &str| {
            let path = temp.path().join(name);
            std::fs::create_dir(&path).expect("mkdir");
            path
        };
        let stale = [make("vireo-no-hooks-4120"), make("vireo-no-hooks-7")];
        let kept = [
            make("vireo-no-hooks"),
            make("vireo-no-hooks-abc"),
            make("vireo-no-hooks-"),
            make("other-4120"),
        ];
        let used = make("vireo-no-hooks-99");
        std::fs::write(used.join("pre-commit"), "x").expect("write");
        remove_stale_folders(temp.path());
        assert!(stale.iter().all(|path| !path.exists()), "stale folders");
        assert!(kept.iter().all(|path| path.exists()), "other folders");
        assert!(used.exists(), "a folder with something in it");
    }

    /// The tests that set which folders are restricted take turns: the setting is the process's.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// A repository whose pre-commit hook leaves a file behind when it runs.
    fn with_hook() -> Option<Sandbox> {
        let sb = Sandbox::new(true)?;
        sb.write(
            ".git/hooks/pre-commit",
            "#!/bin/sh
touch hook-ran
",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let hook = sb.at(".git/hooks/pre-commit");
            std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        Some(sb)
    }

    #[test]
    fn a_hook_runs_when_the_folder_is_not_restricted_and_not_when_it_is() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = with_hook() else {
            return;
        };
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        sb.write(
            "a.txt", "a
",
        );
        sb.git(&["add", "a.txt"]);
        sb.repo().commit("restricted", false).expect("committed");
        assert!(
            !sb.at("hook-ran").exists(),
            "the hook ran in a restricted folder"
        );
        restrict_where(|_| false);
        sb.write(
            "b.txt", "b
",
        );
        sb.git(&["add", "b.txt"]);
        sb.repo().commit("trusted", false).expect("committed");
        assert!(sb.at("hook-ran").exists(), "the hook is a working one");
    }

    #[test]
    fn a_filter_the_repository_defines_does_not_run_in_a_restricted_folder() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = Sandbox::new(true) else {
            return;
        };
        sb.git(&["config", "filter.mark.clean", "touch filter-ran && cat"]);
        sb.write(
            ".gitattributes",
            "*.txt filter=mark
",
        );
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        sb.write(
            "a.txt", "a
",
        );
        let repo = sb.repo();
        repo.stage(&[sb.at("a.txt")]).expect("staged");
        assert!(
            !sb.at("filter-ran").exists(),
            "the filter ran in a restricted folder"
        );
        restrict_where(|_| false);
        sb.write(
            "b.txt", "b
",
        );
        repo.stage(&[sb.at("b.txt")]).expect("staged");
        assert!(sb.at("filter-ran").exists(), "the filter is a working one");
    }

    /// A repository with a committed `a.txt` that has since been changed to another content of
    /// the same size, with a filter that leaves a file behind when it runs on `*.txt`.
    fn with_changed_file_and_filter() -> Option<Sandbox> {
        let sb = Sandbox::new(true)?;
        sb.commit_files(&[("a.txt", "a\n")]);
        sb.git(&["config", "filter.mark.clean", "touch filter-ran && cat"]);
        sb.git(&["config", "filter.mark.smudge", "touch smudge-ran && cat"]);
        sb.write(".gitattributes", "*.txt filter=mark\n");
        std::thread::sleep(std::time::Duration::from_millis(20));
        sb.write("a.txt", "b\n");
        Some(sb)
    }

    #[test]
    fn reading_the_status_runs_no_filter_the_repository_names() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = with_changed_file_and_filter() else {
            return;
        };
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        let status = sb.repo().status().expect("status");
        assert!(!status.is_empty(), "the change is seen");
        for marker in ["filter-ran", "smudge-ran"] {
            assert!(
                !sb.at(marker).exists(),
                "{marker}: a filter ran for a status read in a restricted folder"
            );
        }
        restrict_where(|_| false);
        sb.repo().status().expect("status");
        assert!(sb.at("filter-ran").exists(), "the filter is a working one");
    }

    #[test]
    fn a_required_filter_with_a_driver_process_does_not_fail_a_restricted_status() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = with_changed_file_and_filter() else {
            return;
        };
        sb.git(&["config", "filter.mark.process", "touch process-ran"]);
        sb.git(&["config", "filter.mark.required", "true"]);
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        let status = sb.repo().status().expect("status");
        restrict_where(|_| false);
        assert!(!status.is_empty(), "the change is seen");
        assert!(!sb.at("process-ran").exists(), "a driver process started");
    }

    #[test]
    fn a_filter_whose_name_holds_an_equals_sign_does_not_run_and_the_command_is_refused() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = Sandbox::new(true) else {
            return;
        };
        sb.git(&["config", "filter.a=b.clean", "touch filter-ran && cat"]);
        sb.write(".gitattributes", "*.txt filter=a=b\n");
        sb.write("a.txt", "a\n");
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        let staged = sb.repo().stage(&[sb.at("a.txt")]);
        restrict_where(|_| false);
        assert!(matches!(staged, Err(GitError::Untrusted(_))), "{staged:?}");
        assert!(!sb.at("filter-ran").exists(), "the filter ran");
    }

    #[test]
    fn the_program_that_reaches_a_remote_is_not_run_and_the_fetch_is_refused() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = Sandbox::with_remote() else {
            return;
        };
        sb.git(&["config", "remote.origin.uploadpack", "touch upload-ran #"]);
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        let fetched = sb.repo().fetch();
        restrict_where(|_| false);
        assert!(
            matches!(fetched, Err(GitError::Untrusted(_))),
            "{fetched:?}"
        );
        assert!(!sb.at("upload-ran").exists(), "the program ran");
        let _ = sb.repo().fetch();
        assert!(sb.at("upload-ran").exists(), "the program is a working one");
    }

    #[test]
    fn an_address_that_names_a_command_is_not_followed_in_a_restricted_folder() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = Sandbox::new(true) else {
            return;
        };
        sb.git(&["config", "protocol.ext.allow", "always"]);
        sb.git(&["remote", "add", "origin", "ext::touch ext-ran"]);
        let folder = sb.at(".");
        restrict_where(move |asked| asked.starts_with(&folder));
        let _ = sb.repo().fetch();
        restrict_where(|_| false);
        assert!(!sb.at("ext-ran").exists(), "the command ran");
        let _ = sb.repo().fetch();
        assert!(sb.at("ext-ran").exists(), "the command is a working one");
    }

    #[test]
    fn a_work_tree_the_repository_points_at_does_not_make_it_trusted() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(sb) = with_changed_file_and_filter() else {
            return;
        };
        let trusted = tempfile::tempdir().expect("temp dir");
        let work = trusted.path().join("tree");
        std::fs::create_dir_all(&work).expect("work tree");
        std::fs::write(work.join("a.txt"), "b\n").expect("file");
        sb.write(
            ".git/info/attributes",
            "*.txt filter=mark
",
        );
        sb.git(&["config", "core.worktree", &work.to_string_lossy()]);
        let repo = Repository::discover(&sb.at("."))
            .expect("discover")
            .expect("repository");
        assert_eq!(
            repo.workdir(),
            work,
            "the repository's work tree is where it says"
        );
        let root = trusted.path().to_path_buf();
        restrict_where(move |asked| !asked.starts_with(&root));
        let status = repo.status();
        restrict_where(|_| false);
        status.expect("status");
        for marker in ["filter-ran", "smudge-ran"] {
            assert!(!work.join(marker).exists(), "{marker} ran in the work tree");
            assert!(!sb.at(marker).exists(), "{marker} ran in the folder opened");
        }
    }

    #[test]
    fn nothing_is_restricted_until_the_application_says_so() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        *PROBE.write().unwrap_or_else(PoisonError::into_inner) = None;
        assert!(!is_restricted(Path::new("/anywhere")));
        assert_eq!(
            arguments(Path::new("/anywhere"), &[]).expect("none").len(),
            0
        );
    }
}
