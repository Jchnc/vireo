//! Pure helpers behind the tree's file operations: name checks, paths for
//! the clipboard and the text selected when renaming.

use std::ops::Range;
use std::path::{Path, PathBuf};

/// What the file system the tree lists accepts as a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rules {
    /// `README` and `readme` are the same name.
    pub case_insensitive: bool,
    /// Names must also be valid for the Windows API.
    pub windows_names: bool,
}

impl Rules {
    /// A remote folder follows its host, which is assumed to be case
    /// sensitive and permissive; local disks follow this machine.
    pub(super) fn new(remote: bool) -> Self {
        Self {
            case_insensitive: !remote && cfg!(any(windows, target_os = "macos")),
            windows_names: !remote && cfg!(windows),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameProblem {
    Separator,
    DotName,
    ReservedChar,
    TrailingDot,
    Exists,
}

impl NameProblem {
    pub(super) fn message(self, name: &str) -> String {
        match self {
            Self::Separator => "A name can't contain \"/\" or \"\\\".".into(),
            Self::DotName => format!("\"{name}\" isn't a valid name."),
            Self::ReservedChar => "A name can't contain any of < > : \" | ? *".into(),
            Self::TrailingDot => "A name can't end with a period.".into(),
            Self::Exists => format!("\"{name}\" already exists here."),
        }
    }
}

/// What is wrong with `name` as a new child next to `siblings`, if anything.
/// Callers leave out of `siblings` the entry being renamed, so that changing
/// only the case of a name is allowed.
pub(super) fn check_name<'a>(
    name: &str,
    siblings: impl IntoIterator<Item = &'a str>,
    rules: Rules,
) -> Option<NameProblem> {
    if name.contains(['/', '\\']) {
        return Some(NameProblem::Separator);
    }
    if name == "." || name == ".." {
        return Some(NameProblem::DotName);
    }
    if rules.windows_names {
        if name
            .chars()
            .any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return Some(NameProblem::ReservedChar);
        }
        if name.ends_with('.') {
            return Some(NameProblem::TrailingDot);
        }
    }
    let same = |other: &str| {
        if rules.case_insensitive {
            other.to_lowercase() == name.to_lowercase()
        } else {
            other == name
        }
    };
    siblings
        .into_iter()
        .any(same)
        .then_some(NameProblem::Exists)
}

/// Whether two names differ only in letter case, which on a case-insensitive
/// file system means the target already "exists" as the file being renamed.
pub(super) fn differs_only_by_case(a: &str, b: &str, rules: Rules) -> bool {
    rules.case_insensitive && a != b && a.to_lowercase() == b.to_lowercase()
}

/// Byte range of `name` to select when renaming: the whole name for folders
/// and dotfiles, otherwise everything before the last extension.
pub(super) fn rename_selection(name: &str, is_dir: bool) -> Range<usize> {
    if is_dir {
        return 0..name.len();
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => 0..dot,
        _ => 0..name.len(),
    }
}

/// `path` relative to `root` with `/` separators on every platform, for
/// pasting into commands and documents.
pub(super) fn relative_path(root: &Path, path: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let text = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    if text.is_empty() { ".".into() } else { text }
}

/// The folder that new items go into: the clicked folder, or the parent of
/// the clicked file. The empty area below the rows counts as the root folder.
pub(super) fn target_dir(root: &Path, clicked: &Path, is_dir: bool) -> PathBuf {
    if is_dir {
        clicked.to_path_buf()
    } else {
        clicked.parent().unwrap_or(root).to_path_buf()
    }
}

/// Where `path` ends up after `from` was moved to `to`, when it was inside.
pub(super) fn rebase(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    // Joining an empty path would leave a trailing separator.
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: Rules = Rules {
        case_insensitive: false,
        windows_names: false,
    };
    const WINDOWS: Rules = Rules {
        case_insensitive: true,
        windows_names: true,
    };

    #[test]
    fn separators_and_dot_names_are_rejected() {
        assert_eq!(check_name("a/b", [], LINUX), Some(NameProblem::Separator));
        assert_eq!(check_name("a\\b", [], LINUX), Some(NameProblem::Separator));
        assert_eq!(check_name("..", [], LINUX), Some(NameProblem::DotName));
        assert_eq!(check_name(".", [], LINUX), Some(NameProblem::DotName));
        assert_eq!(check_name(".gitignore", [], LINUX), None);
        assert_eq!(check_name("a:b", [], LINUX), None);
    }

    #[test]
    fn windows_rules_reject_what_the_api_refuses() {
        assert_eq!(
            check_name("a:b", [], WINDOWS),
            Some(NameProblem::ReservedChar)
        );
        assert_eq!(
            check_name("what?", [], WINDOWS),
            Some(NameProblem::ReservedChar)
        );
        assert_eq!(
            check_name("dots.", [], WINDOWS),
            Some(NameProblem::TrailingDot)
        );
        assert_eq!(check_name("main.rs", [], WINDOWS), None);
    }

    #[test]
    fn existing_siblings_collide_by_the_file_system_case_rules() {
        let siblings = ["README.md", "src"];
        assert_eq!(
            check_name("src", siblings, LINUX),
            Some(NameProblem::Exists)
        );
        assert_eq!(check_name("SRC", siblings, LINUX), None);
        assert_eq!(
            check_name("SRC", siblings, WINDOWS),
            Some(NameProblem::Exists)
        );
        assert_eq!(check_name("docs", siblings, WINDOWS), None);
    }

    #[test]
    fn case_only_changes_need_a_case_insensitive_file_system() {
        assert!(differs_only_by_case("a.txt", "A.txt", WINDOWS));
        assert!(!differs_only_by_case("a.txt", "a.txt", WINDOWS));
        assert!(!differs_only_by_case("a.txt", "b.txt", WINDOWS));
        assert!(!differs_only_by_case("a.txt", "A.txt", LINUX));
    }

    #[test]
    fn rename_selects_the_name_without_its_extension() {
        assert_eq!(rename_selection("main.rs", false), 0..4);
        assert_eq!(rename_selection("archive.tar.gz", false), 0..11);
        assert_eq!(rename_selection("Makefile", false), 0..8);
        assert_eq!(rename_selection(".gitignore", false), 0..10);
        assert_eq!(rename_selection("v1.2", true), 0..4);
        assert_eq!(rename_selection("é.rs", false), 0..2);
    }

    #[test]
    fn relative_paths_use_forward_slashes() {
        let root = Path::new("project");
        let nested = root.join("src").join("lib.rs");
        assert_eq!(relative_path(root, &nested), "src/lib.rs");
        assert_eq!(relative_path(root, root), ".");
    }

    #[test]
    fn new_items_go_into_the_clicked_folder_or_the_parent_of_a_file() {
        let root = Path::new("project");
        let dir = root.join("src");
        let file = dir.join("lib.rs");
        assert_eq!(target_dir(root, &dir, true), dir);
        assert_eq!(target_dir(root, &file, false), dir);
        assert_eq!(target_dir(root, root, true), root);
    }

    #[test]
    fn rebase_moves_paths_inside_the_renamed_folder() {
        let from = Path::new("project/old");
        let to = Path::new("project/new");
        assert_eq!(
            rebase(Path::new("project/old/a/b.rs"), from, to),
            Some(PathBuf::from("project/new/a/b.rs"))
        );
        assert_eq!(rebase(from, from, to), Some(PathBuf::from("project/new")));
        assert_eq!(rebase(Path::new("project/older"), from, to), None);
    }
}
