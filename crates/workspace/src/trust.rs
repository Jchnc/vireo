//! Which folders may run their own code.
//!
//! A folder that was opened for the first time can hold things that run: tasks, the programs a
//! launch configuration starts, test runners, the formatters installed in `node_modules`. Until
//! the user says they know the folder, Vireo keeps it *restricted*: everything that only shows
//! or edits files works, and what would run the folder's code is switched off, with the reason
//! given where it is. This module is the decision and the words, as plain data; the windows
//! apply it.
//!
//! The user trusts a folder, and a trusted folder covers the folders inside it, so trusting
//! the folder that holds all of one's projects trusts every one of them. The list is kept in
//! the user's settings file as `security.trusted_folders`, and `security.workspace_trust`
//! turns the whole mechanism off. Remote folders are decided like local ones, by their path
//! under the virtual root of the host.

use std::path::{Component, Path, PathBuf};

use vireo_ui::gpui::{App, Global};

use crate::settings::SecuritySettings;

/// What Restricted Mode switches off, for the explanations and the reasons given where an
/// action is disabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// Tasks and the run buttons of the editor.
    Tasks,
    /// Debug sessions, and the tasks a launch configuration runs before it.
    Debugging,
    /// Finding and running tests.
    Tests,
    /// The formatters and the configuration a project brings along.
    Tools,
    /// The build scripts, plugins and interpreters a language server would take from the folder.
    Servers,
    /// The hooks and the programs a repository's configuration names.
    Git,
    /// Extensions loaded from a folder under development.
    Extensions,
}

impl Limit {
    /// Every limit, in the order the explanation lists them.
    pub const ALL: [Self; 7] = [
        Self::Tasks,
        Self::Debugging,
        Self::Tests,
        Self::Tools,
        Self::Servers,
        Self::Git,
        Self::Extensions,
    ];

    /// What it is called in a list.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tasks => "Tasks and run buttons",
            Self::Debugging => "Debug sessions and the tasks they start",
            Self::Tests => "Test discovery and test runs",
            Self::Tools => "Prettier and Biome from node_modules",
            Self::Servers => "Build scripts, plugins and interpreters of language servers",
            Self::Git => "Git hooks and the programs a repository configures",
            Self::Extensions => "Extensions loaded from the folder",
        }
    }

    /// Why the action is disabled, which is what a disabled button or list item says.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Tasks => "Restricted mode: trust this folder to run its tasks.",
            Self::Debugging => "Restricted mode: trust this folder to debug it.",
            Self::Tests => "Restricted mode: trust this folder to run its tests.",
            Self::Tools => "Restricted mode: trust this folder to use the tools it installs.",
            Self::Servers => {
                "Restricted mode: language servers run without this folder's build scripts and plugins until you trust it."
            }
            Self::Git => {
                "Restricted mode: git runs without this repository's hooks and configured programs until you trust the folder."
            }
            Self::Extensions => "Restricted mode: trust this folder to load extensions from it.",
        }
    }
}

/// Why a folder may run its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    /// Restricted Mode is turned off, so every folder may.
    Off,
    /// The user trusted this folder or one that holds it; the entry is as it is written in
    /// the list.
    Entry(String),
}

/// Whether a folder may run its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It may, and why.
    Trusted(Basis),
    /// It may not, until it is trusted.
    Restricted,
}

impl Standing {
    /// Whether the folder may run its code.
    pub fn is_trusted(&self) -> bool {
        matches!(self, Self::Trusted(_))
    }
}

/// One folder of the list, as written and as compared.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    written: String,
    key: String,
}

/// The decision, made from the settings: whether Restricted Mode is on and which folders the
/// user trusts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trust {
    enabled: bool,
    entries: Vec<Entry>,
    /// The folders the user answered the bar for with Keep Restricted.
    kept: Vec<Entry>,
}

impl Global for Trust {}

/// Whether `folder` may run its code under the settings in effect. Before the settings are
/// applied nothing is trusted.
pub fn standing(cx: &App, folder: &Path) -> Standing {
    cx.try_global::<Trust>()
        .map_or(Standing::Restricted, |trust| trust.standing(folder))
}

/// The folders the settings in effect trust, as written.
pub fn trusted_folders(cx: &App) -> Vec<String> {
    cx.try_global::<Trust>()
        .map(|trust| trust.entries().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Whether the user chose to keep `folder` restricted, so that the bar does not ask again.
pub fn is_kept(cx: &App, folder: &Path) -> bool {
    cx.try_global::<Trust>()
        .is_some_and(|trust| trust.is_kept(folder))
}

/// The folders the user chose to keep restricted, as written.
pub fn kept_folders(cx: &App) -> Vec<String> {
    cx.try_global::<Trust>()
        .map(|trust| trust.kept_entries().map(str::to_owned).collect())
        .unwrap_or_default()
}

impl Trust {
    /// What the settings decide.
    pub fn from_settings(settings: &SecuritySettings) -> Self {
        Self::new(settings.workspace_trust, &settings.trusted_folders)
            .keeping(&settings.kept_restricted)
    }

    /// Restricted Mode `enabled` or not, with the folders in `list` trusted. An entry that is
    /// not an absolute path, which could cover nothing in particular, is left out.
    pub fn new(enabled: bool, list: &[String]) -> Self {
        Self {
            enabled,
            entries: entries_of(list),
            kept: Vec::new(),
        }
    }

    /// The same decision, with the folders in `list` marked as kept restricted.
    #[must_use]
    pub fn keeping(mut self, list: &[String]) -> Self {
        self.kept = entries_of(list);
        self
    }

    /// Whether the user chose to keep exactly `folder` restricted. Unlike trust this does not
    /// cover the folders inside: the answer was given for one folder.
    pub fn is_kept(&self, folder: &Path) -> bool {
        let key = key_of(folder);
        self.kept.iter().any(|entry| entry.key == key)
    }

    /// The folders kept restricted as the user wrote them, in the order of the list.
    pub fn kept_entries(&self) -> impl Iterator<Item = &str> {
        self.kept.iter().map(|entry| entry.written.as_str())
    }

    /// Whether `folder` may run its code, and why.
    pub fn standing(&self, folder: &Path) -> Standing {
        if !self.enabled {
            return Standing::Trusted(Basis::Off);
        }
        let key = key_of(folder);
        self.entries
            .iter()
            .find(|entry| covers(&entry.key, &key))
            .map_or(Standing::Restricted, |entry| {
                Standing::Trusted(Basis::Entry(entry.written.clone()))
            })
    }

    /// The trusted folders as the user wrote them, in the order of the list.
    pub fn entries(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.written.as_str())
    }
}

/// The list of trusted folders once `folder` is trusted: `list` with the folder added, unless
/// a folder in it covers it already, and without the entries it covers, which it makes
/// redundant.
pub fn trusting(list: &[String], folder: &Path) -> Vec<String> {
    let key = key_of(folder);
    let mut trusted: Vec<String> = Vec::with_capacity(list.len() + 1);
    let mut covered = false;
    for written in list {
        let entry = key_of(Path::new(written.trim()));
        if covers(&entry, &key) {
            covered = true;
        }
        if !covers(&key, &entry) || key == entry {
            trusted.push(written.clone());
        }
    }
    if !covered {
        trusted.push(folder.display().to_string());
    }
    trusted
}

/// The list of folders kept restricted once `folder` is added to it, unless it is there.
pub fn keeping(list: &[String], folder: &Path) -> Vec<String> {
    let key = key_of(folder);
    let mut kept = list.to_vec();
    if !list
        .iter()
        .any(|written| key_of(Path::new(written.trim())) == key)
    {
        kept.push(folder.display().to_string());
    }
    kept
}

/// The folders of `kept` that no entry of `trusted` covers: a folder that is trusted has no
/// answer to remember.
pub fn pruned(kept: &[String], trusted: &[String]) -> Vec<String> {
    let trust = Trust::new(true, trusted);
    kept.iter()
        .filter(|written| !trust.standing(Path::new(written.trim())).is_trusted())
        .cloned()
        .collect()
}

/// The list of trusted folders once `entry`, as written in it, is removed.
pub fn forgetting(list: &[String], entry: &str) -> Vec<String> {
    list.iter()
        .filter(|written| written.as_str() != entry)
        .cloned()
        .collect()
}

/// The folder around `folder` that is worth offering to trust along with it, the one where
/// projects are kept. The top of a drive and the user's home folder, or what holds it, are not:
/// they hold everything, and trusting them is trusting all of it.
pub fn offered_parent(folder: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let parent = folder.parent()?;
    parent.file_name()?;
    if home.is_some_and(|home| covers(&key_of(parent), &key_of(home))) {
        return None;
    }
    Some(parent.to_path_buf())
}

/// The entries a list of folders makes: those that are absolute paths, which could cover
/// something in particular.
fn entries_of(list: &[String]) -> Vec<Entry> {
    list.iter()
        .filter(|written| Path::new(written.trim()).is_absolute())
        .map(|written| Entry {
            written: written.clone(),
            key: key_of(Path::new(written.trim())),
        })
        .collect()
}

/// What `folder` is compared by: its parts joined with `/`, without a `.`, a `..` or a closing
/// separator, and in lower case where the file system ignores case.
///
/// Only the ASCII letters of a folder of this machine's own disks are folded. A folder on a host
/// or in WSL is on a file system that tells `App` from `app`, and names that Unicode folds
/// together, such as a Kelvin sign and `k`, are two names on NTFS: a folder is never trusted
/// for being spelled like another, and one whose case is spelled otherwise is asked about.
fn key_of(folder: &Path) -> String {
    let mut key = String::new();
    let mut parts: Vec<String> = Vec::new();
    for component in folder.components() {
        match component {
            Component::Prefix(prefix) => {
                let text = prefix.as_os_str().to_string_lossy().replace('\\', "/");
                // `\\?\C:` is the same drive as `C:`.
                key.push_str(text.strip_prefix("//?/").unwrap_or(&text));
            }
            Component::RootDir => key.push('/'),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(part) => parts.push(part.to_string_lossy().into_owned()),
        }
    }
    key.push_str(&parts.join("/"));
    let key = key.trim_end_matches('/');
    if ignores_case(folder) {
        key.to_ascii_lowercase()
    } else {
        key.to_owned()
    }
}

/// Whether the file system that holds `folder` ignores the case of names: the disks of Windows,
/// but not a host, which is a Unix system whatever this machine is, nor a WSL distribution.
fn ignores_case(folder: &Path) -> bool {
    if !cfg!(windows) || vireo_remote::is_remote_path(folder) {
        return false;
    }
    !matches!(
        folder.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(
                prefix.kind(),
                std::path::Prefix::UNC(server, _) | std::path::Prefix::VerbatimUNC(server, _)
                    if server.eq_ignore_ascii_case("wsl$")
                        || server.eq_ignore_ascii_case("wsl.localhost")
            )
    )
}

/// Whether the folder `entry` is `path`, or holds it.
fn covers(entry: &str, path: &str) -> bool {
    path == entry
        || path
            .strip_prefix(entry)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An absolute path of the platform with the parts of `rest` below a base.
    fn at(rest: &str) -> PathBuf {
        let base = if cfg!(windows) { "C:/" } else { "/" };
        Path::new(base).join(rest)
    }

    fn list(entries: &[&str]) -> Vec<String> {
        entries
            .iter()
            .map(|entry| at(entry).display().to_string())
            .collect()
    }

    #[test]
    fn a_folder_nobody_trusted_is_restricted() {
        let trust = Trust::new(true, &list(&["work/app"]));
        assert_eq!(trust.standing(&at("work/other")), Standing::Restricted);
        assert!(!trust.standing(&at("work")).is_trusted());
    }

    #[test]
    fn a_trusted_folder_and_the_folders_inside_it_are_trusted() {
        let written = list(&["work/app"]);
        let trust = Trust::new(true, &written);
        assert_eq!(
            trust.standing(&at("work/app")),
            Standing::Trusted(Basis::Entry(written[0].clone()))
        );
        assert!(trust.standing(&at("work/app/crates/core")).is_trusted());
    }

    #[test]
    fn a_folder_that_only_starts_like_a_trusted_one_is_not_inside_it() {
        let trust = Trust::new(true, &list(&["work/app"]));
        assert!(!trust.standing(&at("work/app-two")).is_trusted());
        assert!(!trust.standing(&at("work/ap")).is_trusted());
    }

    #[test]
    fn trusting_a_parent_covers_every_folder_in_it() {
        let trust = Trust::new(true, &list(&["work"]));
        assert!(trust.standing(&at("work/a")).is_trusted());
        assert!(trust.standing(&at("work/b/c/d")).is_trusted());
        assert!(!trust.standing(&at("home/a")).is_trusted());
    }

    #[test]
    fn dots_in_a_path_do_not_get_a_folder_out_of_its_parent() {
        let trust = Trust::new(true, &list(&["work/app"]));
        assert!(!trust.standing(&at("work/app/../secret")).is_trusted());
        assert!(trust.standing(&at("work/./app/src")).is_trusted());
    }

    #[test]
    fn a_closing_separator_changes_nothing() {
        let mut written = at("work/app").display().to_string();
        written.push(std::path::MAIN_SEPARATOR);
        let trust = Trust::new(true, &[written]);
        assert!(trust.standing(&at("work/app")).is_trusted());
        assert!(trust.standing(&at("work/app/src")).is_trusted());
    }

    #[test]
    fn turned_off_every_folder_is_trusted() {
        let trust = Trust::new(false, &[]);
        assert_eq!(
            trust.standing(&at("anywhere")),
            Standing::Trusted(Basis::Off)
        );
    }

    #[test]
    fn an_entry_that_is_not_an_absolute_path_covers_nothing() {
        let trust = Trust::new(true, &[String::new(), "app".to_owned(), "  ".to_owned()]);
        assert_eq!(trust.entries().count(), 0);
        assert!(!trust.standing(&at("app")).is_trusted());
    }

    #[cfg(windows)]
    #[test]
    fn windows_ignores_case_and_the_verbatim_prefix() {
        let trust = Trust::new(true, &["C:\\Work\\App".to_owned()]);
        assert!(trust.standing(Path::new("c:\\work\\app\\src")).is_trusted());
        assert!(
            trust
                .standing(Path::new("\\\\?\\C:\\Work\\App"))
                .is_trusted()
        );
        assert!(!trust.standing(Path::new("D:\\Work\\App")).is_trusted());
    }

    #[cfg(windows)]
    #[test]
    fn a_remote_folder_is_decided_by_its_path_under_the_host() {
        let trust = Trust::new(true, &["\\\\vireo-ssh\\build\\home\\ada".to_owned()]);
        assert!(
            trust
                .standing(Path::new("\\\\vireo-ssh\\build\\home\\ada\\proj"))
                .is_trusted()
        );
        assert!(
            !trust
                .standing(Path::new("\\\\vireo-ssh\\other\\home\\ada\\proj"))
                .is_trusted()
        );
        assert!(
            !trust
                .standing(Path::new("\\\\vireo-ssh\\build\\home\\bob"))
                .is_trusted()
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_of_a_host_or_of_wsl_is_not_told_from_another_by_case_alone() {
        let trust = Trust::new(
            true,
            &[
                r"\\vireo-ssh\build\home\ada\app".to_owned(),
                r"\\wsl$\Ubuntu\home\ada\app".to_owned(),
            ],
        );
        let trusted = |path: &str| trust.standing(Path::new(path)).is_trusted();
        assert!(trusted(r"\\vireo-ssh\build\home\ada\app\src"));
        assert!(!trusted(r"\\vireo-ssh\build\home\ada\App"));
        assert!(trusted(r"\\wsl$\Ubuntu\home\ada\app"));
        assert!(!trusted(r"\\wsl$\Ubuntu\home\ada\APP"));
    }

    #[cfg(windows)]
    #[test]
    fn a_name_that_unicode_folds_to_another_is_not_that_folder() {
        // The Kelvin sign, which `to_lowercase` makes a `k` and NTFS keeps as its own letter.
        let trust = Trust::new(true, &[r"C:\work\kit".to_owned()]);
        assert!(
            !trust
                .standing(Path::new("C:\\work\\\u{212a}it"))
                .is_trusted()
        );
    }

    #[cfg(not(windows))]
    #[test]
    fn case_tells_two_folders_apart_where_the_file_system_does() {
        let trust = Trust::new(true, &list(&["work/app"]));
        assert!(trust.standing(&at("work/app/src")).is_trusted());
        assert!(!trust.standing(&at("work/App")).is_trusted());
    }

    #[test]
    fn trusting_a_folder_adds_it_once() {
        let once = trusting(&[], &at("work/app"));
        assert_eq!(once, list(&["work/app"]));
        assert_eq!(trusting(&once, &at("work/app")), once);
        // A folder inside a trusted one needs no entry of its own.
        assert_eq!(trusting(&once, &at("work/app/sub")), once);
    }

    #[test]
    fn trusting_a_parent_replaces_the_entries_it_covers() {
        let before = list(&["work/a", "work/b", "home/c"]);
        let after = trusting(&before, &at("work"));
        assert_eq!(after, [list(&["home/c"]), list(&["work"])].concat());
    }

    #[test]
    fn forgetting_removes_the_entry_as_written() {
        let before = list(&["work/a", "work/b"]);
        assert_eq!(forgetting(&before, &before[0]), [before[1].clone()]);
        assert_eq!(forgetting(&before, "nothing"), before);
    }

    #[test]
    fn a_kept_folder_is_exactly_that_folder() {
        let trust = Trust::new(true, &[]).keeping(&list(&["work/app"]));
        assert!(trust.is_kept(&at("work/app")));
        assert!(trust.is_kept(&at("work/./app/")));
        assert!(
            !trust.is_kept(&at("work/app/src")),
            "not the folders inside"
        );
        assert!(!trust.is_kept(&at("work")));
        assert_eq!(trust.kept_entries().count(), 1);
    }

    #[test]
    fn keeping_a_folder_restricted_adds_it_once() {
        let once = keeping(&[], &at("work/app"));
        assert_eq!(once, list(&["work/app"]));
        assert_eq!(keeping(&once, &at("work/app/")), once);
        assert_eq!(
            keeping(&once, &at("work/other")),
            list(&["work/app", "work/other"])
        );
    }

    #[test]
    fn trusting_a_folder_ends_the_answer_kept_for_it() {
        let kept = list(&["work/a", "work/b", "home/c"]);
        let after = pruned(&kept, &list(&["work"]));
        assert_eq!(after, list(&["home/c"]));
        assert_eq!(pruned(&kept, &[]), kept);
    }

    #[test]
    fn the_parent_offered_holds_projects_and_not_everything() {
        let home = at("users/ada");
        let offered = |folder: &str| offered_parent(&at(folder), Some(&home));
        assert_eq!(offered("work/app"), Some(at("work")));
        assert_eq!(offered("users/ada/proj"), None, "that is the home folder");
        assert_eq!(offered("users/ada/dev/proj"), Some(at("users/ada/dev")));
        assert_eq!(offered("users/proj"), None, "that holds the home folder");
        assert_eq!(offered("work"), None, "that is the top of the drive");
    }

    #[test]
    fn every_limit_has_words() {
        for limit in Limit::ALL {
            assert_ne!(limit.name(), "");
            assert!(limit.reason().starts_with("Restricted mode:"));
        }
    }

    #[test]
    fn the_dialog_lists_every_limit_without_scrolling() {
        assert!(Limit::ALL.len() <= vireo_ui::confirm::LIST_ITEMS);
    }
}
