//! Git in a folder that is not trusted.
//!
//! A repository can name programs for git to run: hooks, a file system monitor, the command
//! that reaches a remote, a program that signs commits or helps with credentials, and the
//! filters and merge drivers its attributes choose. Committing, staging or fetching in a folder
//! the user has not trusted must not start any of them, so git is run there with those settings
//! overridden on the command line, which wins over every configuration file.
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

/// Where git runs, which decides how an empty folder of hooks is named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On this machine.
    Here,
    /// On another machine, which is not told apart from a Unix one.
    Host,
}

/// The options to give git before its command in `folder`, none when the folder is not
/// restricted.
#[must_use]
pub fn arguments(folder: &Path, place: Place) -> Vec<OsString> {
    if !is_restricted(folder) {
        return Vec::new();
    }
    let hooks = match place {
        Place::Here => empty_folder(),
        Place::Host => "/dev/null".to_owned(),
    };
    let local = match place {
        Place::Here => config_entries(folder),
        // Nothing reads a repository's configuration on the other machine from here, so only
        // what holds for every repository is overridden there.
        Place::Host => Vec::new(),
    };
    let mut args = Vec::new();
    for (key, value) in overrides(&local, &hooks) {
        args.push("-c".into());
        args.push(format!("{key}={value}").into());
    }
    args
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
}

/// How a setting that names a program is made harmless, if it names one.
fn neutral(entry: &Entry) -> Option<Neutral> {
    let sub = entry.subsection.as_deref();
    Some(match (entry.section.as_str(), sub, entry.name.as_str()) {
        ("core", None, "sshcommand") => Neutral::Value("ssh"),
        ("gpg", None | Some("openpgp"), "program") => Neutral::Value("gpg"),
        ("gpg", Some("x509"), "program") => Neutral::Value("gpgsm"),
        ("gpg", Some("ssh"), "program") => Neutral::Value("ssh-keygen"),
        ("credential", _, "helper") => Neutral::Reset,
        ("filter", Some(_), "clean" | "smudge" | "process") => Neutral::Value(""),
        // A filter that is required but has no command fails every checkout, and a merge driver
        // that fails leaves the file conflicted instead of resolved by a program.
        ("filter", Some(_), "required") | ("merge", Some(_), "driver") => Neutral::Value("false"),
        _ => return None,
    })
}

/// The settings git is run with in a restricted folder: the ones that switch off what every
/// repository can run, then each program the repository's own configuration names, back to what
/// the user's configuration says about it or else to something harmless.
pub(crate) fn overrides(entries: &[Entry], hooks: &str) -> Vec<(String, String)> {
    let mut all = vec![
        ("core.hooksPath".to_owned(), hooks.to_owned()),
        ("core.fsmonitor".to_owned(), "false".to_owned()),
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
            None => {}
        }
    }
    all
}

/// The repository as gix reads it, for a folder that is restricted: a copy that knows none of the
/// filters the repository's own configuration defines, or `None` when the folder is not
/// restricted and `repo` is read as it is. gix runs the `clean` and `smudge` programs of a
/// filter, and a driver process, to compare a file with the index, so reading the status would
/// start whatever the configuration names. The filters of the user's own configuration stay, and
/// with them what the user relies on, such as a repository that stores large files elsewhere.
pub(crate) fn without_local_filters(
    repo: &gix::Repository,
    folder: &Path,
) -> Result<Option<gix::Repository>, GitError> {
    if !is_restricted(folder) {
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
        let all = overrides(&[], "/empty");
        assert_eq!(get(&all, "core.hooksPath"), ["/empty"]);
        assert_eq!(get(&all, "core.fsmonitor"), ["false"]);
        assert_eq!(all.len(), 2);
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
        let all = overrides(&entries, "/empty");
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
        let all = overrides(&entries, "/empty");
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
        let all = overrides(&entries, "/empty");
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
        assert_eq!(overrides(&entries, "/empty").len(), 2);
    }

    #[test]
    fn a_setting_is_replaced_once_however_often_it_is_written() {
        let entries = [
            entry(true, "core.sshcommand", "./a.sh"),
            entry(true, "core.sshcommand", "./b.sh"),
        ];
        let all = overrides(&entries, "/empty");
        assert_eq!(get(&all, "core.sshcommand"), ["ssh"]);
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
    fn nothing_is_restricted_until_the_application_says_so() {
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        *PROBE.write().unwrap_or_else(PoisonError::into_inner) = None;
        assert!(!is_restricted(Path::new("/anywhere")));
        assert_eq!(arguments(Path::new("/anywhere"), Place::Here).len(), 0);
    }
}
