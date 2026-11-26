//! Where a reference points now: which folder it is in, whether the file is still there or went
//! somewhere, and which line it is on after the lines around it changed.
//!
//! This is the logic of references as plain data: the folders that are open are given, and
//! what is on disk or in an editor is asked through closures, so that every edge of it is
//! tested without a window.

use std::path::{Path, PathBuf};

use vireo_scratchpad::{FileRef, RenameLog, join, relative_path, slashed};

use crate::bookmarks::{anchor_of, find_anchor};
use crate::roots;

/// A folder of the window, as references name it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenRoot {
    /// What references call the folder: its path with `/` between the parts.
    pub key: String,
    /// Where the folder is.
    pub path: PathBuf,
}

impl OpenRoot {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            key: slashed(&path),
            path,
        }
    }
}

/// What the folders a reference is looked for in are.
#[derive(Clone, Copy)]
pub(crate) struct Folders<'a> {
    /// The folders that are open.
    pub open: &'a [OpenRoot],
    /// The folder of the project the item belongs to, for the item of a project, which keeps
    /// its references inside the project without naming it.
    pub home: Option<&'a Path>,
    /// Where files went when Vireo renamed them.
    pub renames: &'a RenameLog,
}

/// What a reference leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Resolved {
    /// The file is there, at `path`: where the reference says, or where Vireo moved it to.
    Found { path: PathBuf, renamed: bool },
    /// The file is not there and nothing says where it went.
    Missing { path: PathBuf },
    /// The folder the file is in is not open in this window.
    Closed { root: String },
    /// The reference is not usable: its path leads out of its folder.
    Invalid,
}

/// Whether two folder names are the same one: Windows does not tell `Work` from `work`.
fn same_folder(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Works out where `reference` points. `exists` tells whether a file is there.
pub(crate) fn resolve(
    reference: &FileRef,
    folders: &Folders<'_>,
    exists: impl Fn(&Path) -> bool,
) -> Resolved {
    let base = match &reference.root {
        Some(key) => {
            let open = folders
                .open
                .iter()
                .find(|root| same_folder(&root.key, key))
                .map(|root| root.path.as_path());
            let home = folders.home.filter(|home| same_folder(&slashed(home), key));
            match open.or(home) {
                Some(base) => Some(base),
                None => return Resolved::Closed { root: key.clone() },
            }
        }
        None => folders.home,
    };
    let file = if let Some(base) = base {
        let Some(file) = join(base, &reference.path) else {
            return Resolved::Invalid;
        };
        file
    } else {
        let file = PathBuf::from(&reference.path);
        if !file.is_absolute() {
            return Resolved::Invalid;
        }
        file
    };
    if exists(&file) {
        return Resolved::Found {
            path: file,
            renamed: false,
        };
    }
    match folders.renames.follow(&file) {
        Some(now) if exists(&now) => Resolved::Found {
            path: now,
            renamed: true,
        },
        _ => Resolved::Missing { path: file },
    }
}

/// The reference to the file `file`, at `line` (counted from 1) whose text is `text`, made in
/// an item whose project is in the folder `home`, if it has one. A file in a folder that is
/// open is kept as the folder and the path inside it, the innermost folder when several hold
/// it; a project's own folder is not named. A file in no folder is kept by its whole path.
pub(crate) fn capture(
    file: &Path,
    line: Option<u32>,
    text: Option<&str>,
    folders: &Folders<'_>,
) -> FileRef {
    let anchor = text.map(anchor_of).unwrap_or_default();
    let all: Vec<&Path> = folders
        .open
        .iter()
        .map(|root| root.path.as_path())
        .chain(folders.home)
        .collect();
    let held = roots::innermost(all.iter().copied(), file);
    let Some(root) = held.and_then(|at| all.get(at).copied()) else {
        return FileRef::new(None, &slashed(file), line, &anchor);
    };
    let path = relative_path(file, root).unwrap_or_else(|| slashed(file));
    if folders.home == Some(root) {
        FileRef::new(None, &path, line, &anchor)
    } else {
        FileRef::new(Some(&slashed(root)), &path, line, &anchor)
    }
}

/// The line `row` (from 0) of a file's text, as the editor shows it: without the mark that
/// starts a file in UTF-8 and without its line ending.
pub(crate) fn line_of(text: &str, row: usize) -> Option<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.lines().nth(row).map(str::to_owned)
}

/// Whether an `@` typed after `before`, the character in front of it, asks for a file: at the
/// start of a line or after a space it does, in the middle of a word it is an address such as
/// `me@host`.
pub(crate) fn asks_for_file(before: Option<char>) -> bool {
    before.is_none_or(char::is_whitespace)
}

/// The text of a field once the `@` just typed at its end, which asks for a file, is taken out:
/// `now` is `before` with the `@` added. Nothing when the text changed any other way, so that
/// an `@` that is left, or typed in a word, does not ask again.
pub(crate) fn typed_at(before: &str, now: &str) -> Option<String> {
    let rest = now.strip_suffix('@')?;
    (rest == before && asks_for_file(rest.chars().next_back())).then(|| rest.to_owned())
}

/// Where in a file a reference leads, and how sure that is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Where {
    /// The reference has no line: the top of the file.
    Top,
    /// The line, counted from 0, is the one the reference was made on, as its text shows.
    Exact(usize),
    /// The text of the line was found on another line, counted from 0.
    Moved(usize),
    /// The line has other text now, or too little to tell by, so that the number is all there
    /// is to go by.
    Unverified(usize),
    /// The file has fewer lines than that now: its last line.
    Clamped(usize),
}

impl Where {
    /// The line to go to, counted from 0.
    pub(crate) fn line(self) -> usize {
        match self {
            Self::Top => 0,
            Self::Exact(line)
            | Self::Moved(line)
            | Self::Unverified(line)
            | Self::Clamped(line) => line,
        }
    }

    /// What to tell the user when the line is not where the reference said, or none when it is.
    pub(crate) fn note(self, asked: Option<u32>) -> Option<String> {
        let asked = asked?;
        match self {
            Self::Moved(line) => Some(format!(
                "The line moved from {asked} to {}.",
                line.saturating_add(1)
            )),
            Self::Clamped(line) => Some(format!(
                "Line {asked} is past the end of the file, which now has {} lines.",
                line.saturating_add(1)
            )),
            Self::Top | Self::Exact(_) | Self::Unverified(_) => None,
        }
    }
}

/// Which line of a text of `line_count` lines a reference leads to: the line it was made on
/// when that still has its text, else the nearest line with that text, else the same number,
/// else the last line. `line_text` reads a line.
pub(crate) fn locate(
    reference: &FileRef,
    line_count: usize,
    line_text: impl Fn(usize) -> String,
) -> Where {
    let Some(asked) = reference.line else {
        return Where::Top;
    };
    let Some(last) = line_count.checked_sub(1) else {
        return Where::Clamped(0);
    };
    let want = usize::try_from(asked).map_or(last, |line| line.saturating_sub(1));
    if !reference.anchor.is_empty() {
        // A note keeps only the start of the text of a line, so a line is read as far as the
        // reference goes.
        let length = reference.anchor.chars().count();
        let start_of = |row: usize| {
            let text: String = anchor_of(&line_text(row)).chars().take(length).collect();
            text.trim_end().to_owned()
        };
        if want <= last && start_of(want) == reference.anchor {
            return Where::Exact(want);
        }
        if let Some(found) = find_anchor(&reference.anchor, want, line_count, start_of) {
            return Where::Moved(found);
        }
    }
    if want > last {
        Where::Clamped(last)
    } else {
        Where::Unverified(want)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn path(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    fn open(paths: &[PathBuf]) -> Vec<OpenRoot> {
        paths.iter().cloned().map(OpenRoot::new).collect()
    }

    /// The files that "exist".
    fn there(files: &[PathBuf]) -> impl Fn(&Path) -> bool {
        let files: HashSet<PathBuf> = files.iter().cloned().collect();
        move |file| files.contains(file)
    }

    #[test]
    fn a_project_items_reference_is_found_inside_the_project() {
        let home = path(&["work", "app"]);
        let file = home.join("src").join("main.rs");
        let renames = RenameLog::default();
        let open = open(std::slice::from_ref(&home));
        let folders = Folders {
            open: &open,
            home: Some(&home),
            renames: &renames,
        };
        let reference = capture(&file, Some(3), Some("  fn main() {"), &folders);
        assert_eq!(reference.root, None, "the project is not named");
        assert_eq!(reference.path, "src/main.rs");
        assert_eq!(reference.anchor, "fn main() {");
        assert_eq!(
            resolve(&reference, &folders, there(std::slice::from_ref(&file))),
            Resolved::Found {
                path: file,
                renamed: false
            }
        );
    }

    #[test]
    fn a_project_found_somewhere_else_still_finds_its_files() {
        let (mine, theirs) = (path(&["work", "app"]), path(&["elsewhere", "app"]));
        let renames = RenameLog::default();
        let (open_mine, open_theirs) = (
            open(std::slice::from_ref(&mine)),
            open(std::slice::from_ref(&theirs)),
        );
        let made = Folders {
            open: &open_mine,
            home: Some(&mine),
            renames: &renames,
        };
        let reference = capture(&mine.join("src").join("lib.rs"), Some(1), None, &made);
        let elsewhere = Folders {
            open: &open_theirs,
            home: Some(&theirs),
            renames: &renames,
        };
        let moved = theirs.join("src").join("lib.rs");
        assert_eq!(
            resolve(&reference, &elsewhere, there(std::slice::from_ref(&moved))),
            Resolved::Found {
                path: moved,
                renamed: false
            }
        );
    }

    #[test]
    fn a_global_items_reference_names_its_folder_and_closed_folders_say_so() {
        let project = path(&["work", "app"]);
        let file = project.join("src").join("main.rs");
        let renames = RenameLog::default();
        let with_project = open(std::slice::from_ref(&project));
        let made = Folders {
            open: &with_project,
            home: None,
            renames: &renames,
        };
        let reference = capture(&file, Some(7), None, &made);
        assert_eq!(reference.root.as_deref(), Some(slashed(&project).as_str()));
        assert_eq!(reference.path, "src/main.rs");
        // The project is open: found.
        assert!(matches!(
            resolve(&reference, &made, there(&[file])),
            Resolved::Found { .. }
        ));
        // The project is not open: shown dimmed, with the way to open it.
        let none: Vec<OpenRoot> = Vec::new();
        let closed = Folders {
            open: &none,
            home: None,
            renames: &renames,
        };
        assert_eq!(
            resolve(&reference, &closed, |_| true),
            Resolved::Closed {
                root: slashed(&project)
            }
        );
    }

    #[test]
    fn the_innermost_of_several_folders_holds_a_file() {
        let (outer, inner) = (path(&["work"]), path(&["work", "app"]));
        let file = inner.join("main.rs");
        let renames = RenameLog::default();
        let both = open(&[outer, inner.clone()]);
        let folders = Folders {
            open: &both,
            home: None,
            renames: &renames,
        };
        let reference = capture(&file, None, None, &folders);
        assert_eq!(reference.root.as_deref(), Some(slashed(&inner).as_str()));
        assert_eq!(reference.path, "main.rs");
    }

    #[test]
    fn a_file_in_another_root_of_a_workspace_is_found_there() {
        let (api, web) = (path(&["work", "api"]), path(&["work", "web"]));
        let file = web.join("src").join("index.ts");
        let renames = RenameLog::default();
        let roots = open(&[api.clone(), web.clone()]);
        // An item of the project at `api`, pointing into `web`.
        let folders = Folders {
            open: &roots,
            home: Some(&api),
            renames: &renames,
        };
        let reference = capture(&file, Some(2), None, &folders);
        assert_eq!(reference.root.as_deref(), Some(slashed(&web).as_str()));
        assert!(matches!(
            resolve(&reference, &folders, there(&[file])),
            Resolved::Found { .. }
        ));
        // `web` closed: the reference says which folder to open.
        let only_api = open(std::slice::from_ref(&api));
        let narrower = Folders {
            open: &only_api,
            ..folders
        };
        assert_eq!(
            resolve(&reference, &narrower, |_| true),
            Resolved::Closed {
                root: slashed(&web)
            }
        );
    }

    #[test]
    fn a_file_in_no_folder_is_kept_by_its_whole_path() {
        let file = std::env::temp_dir().join("loose notes.txt");
        let renames = RenameLog::default();
        let none: Vec<OpenRoot> = Vec::new();
        let folders = Folders {
            open: &none,
            home: None,
            renames: &renames,
        };
        let reference = capture(&file, Some(1), None, &folders);
        assert_eq!(reference.root, None);
        assert_eq!(reference.path, slashed(&file));
        assert_eq!(
            resolve(&reference, &folders, there(std::slice::from_ref(&file))),
            Resolved::Found {
                path: file,
                renamed: false
            }
        );
    }

    #[test]
    fn a_relative_path_with_no_folder_to_be_relative_to_is_not_usable() {
        let renames = RenameLog::default();
        let none: Vec<OpenRoot> = Vec::new();
        let folders = Folders {
            open: &none,
            home: None,
            renames: &renames,
        };
        let reference = FileRef::new(None, "src/main.rs", Some(1), "");
        assert_eq!(resolve(&reference, &folders, |_| true), Resolved::Invalid);
    }

    #[test]
    fn a_shared_reference_cannot_reach_outside_the_project() {
        let home = path(&["work", "app"]);
        let renames = RenameLog::default();
        let roots = open(std::slice::from_ref(&home));
        let folders = Folders {
            open: &roots,
            home: Some(&home),
            renames: &renames,
        };
        let reference = FileRef::new(None, "../../.ssh/id_rsa", None, "");
        assert_eq!(resolve(&reference, &folders, |_| true), Resolved::Invalid);
    }

    #[test]
    fn a_file_renamed_in_vireo_is_followed_and_a_deleted_one_is_missing() {
        let home = path(&["work", "app"]);
        let (old, new) = (home.join("old.rs"), home.join("src").join("new.rs"));
        let mut renames = RenameLog::default();
        renames.record(&old, &new);
        let roots = open(std::slice::from_ref(&home));
        let folders = Folders {
            open: &roots,
            home: Some(&home),
            renames: &renames,
        };
        let reference = FileRef::new(None, "old.rs", Some(4), "");
        assert_eq!(
            resolve(&reference, &folders, there(std::slice::from_ref(&new))),
            Resolved::Found {
                path: new.clone(),
                renamed: true
            }
        );
        // Renamed and then deleted: nothing to follow to.
        assert_eq!(
            resolve(&reference, &folders, |_| false),
            Resolved::Missing { path: old }
        );
        // Deleted with no rename to follow.
        let other = FileRef::new(None, "gone.rs", None, "");
        assert_eq!(
            resolve(&other, &folders, |_| false),
            Resolved::Missing {
                path: home.join("gone.rs")
            }
        );
    }

    #[test]
    fn a_file_moved_with_its_folder_is_followed() {
        let home = path(&["work", "app"]);
        let mut renames = RenameLog::default();
        renames.record(&home.join("src"), &home.join("lib"));
        let roots = open(std::slice::from_ref(&home));
        let folders = Folders {
            open: &roots,
            home: Some(&home),
            renames: &renames,
        };
        let moved = home.join("lib").join("deep").join("a.rs");
        let reference = FileRef::new(None, "src/deep/a.rs", None, "");
        assert_eq!(
            resolve(&reference, &folders, there(std::slice::from_ref(&moved))),
            Resolved::Found {
                path: moved,
                renamed: true
            }
        );
    }

    #[test]
    fn names_with_spaces_and_unicode_are_found() {
        let home = path(&["work", "pro ject"]);
        let file = home.join("docs").join("日本語 notes café.md");
        let renames = RenameLog::default();
        let roots = open(std::slice::from_ref(&home));
        let folders = Folders {
            open: &roots,
            home: Some(&home),
            renames: &renames,
        };
        let reference = capture(&file, Some(2), Some("# ñandú"), &folders);
        assert_eq!(reference.path, "docs/日本語 notes café.md");
        let back = FileRef::from_uri(&reference.uri()).expect("the address reads back");
        assert_eq!(
            resolve(&back, &folders, there(std::slice::from_ref(&file))),
            Resolved::Found {
                path: file,
                renamed: false
            }
        );
    }

    #[test]
    fn a_line_is_read_without_the_mark_that_starts_a_utf8_file() {
        assert_eq!(
            line_of("\u{feff}# Title\nbody\r\n", 0).as_deref(),
            Some("# Title")
        );
        assert_eq!(line_of("a\r\nb\r\n", 1).as_deref(), Some("b"));
        assert_eq!(line_of("a\nb", 2), None);
        assert_eq!(line_of("", 0), None);
    }

    #[test]
    fn a_file_on_a_remote_folder_is_kept_and_found_like_any_other() {
        let root = vireo_remote::root_for("box").join("home").join("me");
        let file = root.join("src").join("main.rs");
        let renames = RenameLog::default();
        // An item of the user's, since the scratchpad's project folders are on this computer.
        let open = open(std::slice::from_ref(&root));
        let folders = Folders {
            open: &open,
            home: None,
            renames: &renames,
        };
        let reference = capture(&file, Some(9), Some("fn main() {"), &folders);
        assert_eq!(reference.root.as_deref(), Some(slashed(&root).as_str()));
        assert_eq!(reference.path, "src/main.rs");
        assert_eq!(
            resolve(&reference, &folders, there(std::slice::from_ref(&file))),
            Resolved::Found {
                path: file,
                renamed: false
            }
        );
        // The host is not connected: its folder is not open, and the chip says so.
        let none: Vec<OpenRoot> = Vec::new();
        let away = Folders {
            open: &none,
            ..folders
        };
        assert!(matches!(
            resolve(&reference, &away, |_| true),
            Resolved::Closed { .. }
        ));
    }

    #[test]
    fn an_at_typed_after_a_space_or_at_the_start_asks_for_a_file() {
        assert_eq!(typed_at("", "@").as_deref(), Some(""));
        assert_eq!(typed_at("fix ", "fix @").as_deref(), Some("fix "));
        assert_eq!(typed_at("fix\t", "fix\t@").as_deref(), Some("fix\t"));
    }

    #[test]
    fn an_at_in_a_word_or_one_that_was_left_asks_for_nothing() {
        assert_eq!(typed_at("mail me", "mail me@"), None, "an address");
        assert_eq!(typed_at("fix @", "fix @x"), None, "typing goes on");
        assert_eq!(typed_at("fix @x", "fix @"), None, "deleting back to an at");
        assert_eq!(typed_at("fix ", "fix"), None);
        assert_eq!(typed_at("a", "ab"), None);
        assert!(asks_for_file(None) && asks_for_file(Some(' ')) && asks_for_file(Some('\n')));
        assert!(!asks_for_file(Some('e')));
    }

    fn lines(text: &'static str) -> (usize, impl Fn(usize) -> String) {
        let all: Vec<&str> = text.lines().collect();
        (all.len(), move |at| all[at].to_owned())
    }

    fn at(line: u32, text: &str) -> FileRef {
        FileRef::new(None, "a.rs", Some(line), text)
    }

    #[test]
    fn a_line_that_is_still_elsewhereis_exact() {
        let (count, text) = lines("one\ntwo\n    let total = 42;\nfour");
        assert_eq!(
            locate(&at(3, "let total = 42;"), count, text),
            Where::Exact(2)
        );
    }

    #[test]
    fn a_line_that_moved_is_found_by_its_text_nearest_first() {
        let (count, text) = lines("new\nnew\none\ntwo\nlet total = 42;\nlet total = 42;\nend");
        // It was line 3 and the nearest copy of its text below is line 5.
        let found = locate(&at(3, "let total = 42;"), count, text);
        assert_eq!(found, Where::Moved(4));
        assert_eq!(
            found.note(Some(3)).as_deref(),
            Some("The line moved from 3 to 5.")
        );
    }

    #[test]
    fn a_reference_that_keeps_only_the_start_of_a_long_line_still_finds_it() {
        let (count, text) = lines(
            "new\nlet total = compute_the_total_of_all_the_items_in_the_list(items, taxes) + more;\nend",
        );
        let kept = FileRef::new(
            None,
            "a.rs",
            Some(1),
            "let total = compute_the_total_of_all_the",
        );
        assert_eq!(locate(&kept, count, text), Where::Moved(1));
    }

    #[test]
    fn a_line_that_moved_up_is_found_too() {
        let (count, text) = lines("let total = 42;\nb\nc\nd\ne\nf");
        assert_eq!(
            locate(&at(6, "let total = 42;"), count, text),
            Where::Moved(0)
        );
    }

    #[test]
    fn a_line_that_was_rewritten_falls_back_to_its_number() {
        let (count, text) = lines("a\nb\nsomething else entirely\nd");
        assert_eq!(
            locate(&at(3, "let total = 42;"), count, text),
            Where::Unverified(2)
        );
        assert_eq!(Where::Unverified(2).note(Some(3)), None);
    }

    #[test]
    fn a_line_with_too_little_text_to_tell_it_by_keeps_its_number() {
        let (count, text) = lines("a\nb\n}\nd\n}\nf");
        assert_eq!(
            locate(&at(5, "}"), count, text),
            Where::Exact(4),
            "still the same"
        );
        let (count, text) = lines("a\nb\n}\nd\ne\nf");
        assert_eq!(locate(&at(5, "}"), count, text), Where::Unverified(4));
    }

    #[test]
    fn a_line_past_the_end_goes_to_the_last_line_and_says_so() {
        let (count, text) = lines("a\nb\nc");
        let found = locate(&at(120, "something"), count, text);
        assert_eq!(found, Where::Clamped(2));
        assert_eq!(found.line(), 2);
        assert_eq!(
            found.note(Some(120)).as_deref(),
            Some("Line 120 is past the end of the file, which now has 3 lines.")
        );
    }

    #[test]
    fn a_line_past_the_end_whose_text_moved_up_is_found() {
        let (count, text) = lines("a\nlet total = 42;\nc");
        assert_eq!(
            locate(&at(120, "let total = 42;"), count, text),
            Where::Moved(1)
        );
    }

    #[test]
    fn an_empty_file_and_a_reference_with_no_line_are_handled() {
        assert_eq!(locate(&at(5, "x"), 0, |_| String::new()), Where::Clamped(0));
        let (count, text) = lines("a\nb");
        let whole = FileRef::new(None, "a.rs", None, "");
        assert_eq!(locate(&whole, count, text), Where::Top);
        assert_eq!(Where::Top.line(), 0);
        let (count, text) = lines("a\nb");
        let zero = FileRef {
            line: Some(0),
            ..whole
        };
        assert_eq!(
            locate(&zero, count, text),
            Where::Unverified(0),
            "line 0 reads as the first"
        );
    }

    #[test]
    fn a_reference_with_no_text_goes_by_its_number() {
        let (count, text) = lines("a\nb\nc");
        assert_eq!(locate(&at(2, ""), count, text), Where::Unverified(1));
    }
}
