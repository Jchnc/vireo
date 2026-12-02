//! Where a reference points now: which folder it is in, whether the file is still there or went
//! somewhere, and which line it is on after the lines around it changed.
//!
//! This is the logic of references as plain data: the folders that are open are given, and
//! what is on disk or in an editor is asked through closures, so that every edge of it is
//! tested without a window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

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

/// Whether two folder names are the same one: Windows and macOS do not tell `Work` from `work`.
fn same_folder(a: &str, b: &str) -> bool {
    if vireo_platform::PATHS_IGNORE_CASE {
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

/// What an `@` that is being typed asks for, so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asking {
    /// A file: what is typed of its path.
    File(String),
    /// A line of a file, after its path and a colon: what is typed of the line.
    Line { path: String, typed: String },
}

/// An `@` being typed and what follows it up to the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mentioning {
    /// Where the `@` is in the text before the cursor, in bytes.
    pub at: usize,
    pub asking: Asking,
}

/// What `before`, the text of a line up to the cursor, says about a mention being typed at its
/// end: an `@` after the start of the line or a space, then a path without spaces, or one in
/// quotes that is not closed yet, and perhaps a colon and some digits.
pub(crate) fn mentioning(before: &str) -> Option<Mentioning> {
    let lines = |tail: &str| {
        tail.bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-')
    };
    before.rmatch_indices('@').find_map(|(at, _)| {
        let previous = before[..at].chars().next_back();
        let starts = previous.is_none_or(|ch| ch.is_whitespace() || matches!(ch, '(' | '[' | '{'));
        if !starts {
            return None;
        }
        let rest = &before[at + 1..];
        let asking = if let Some(quoted) = rest.strip_prefix('"') {
            match quoted.split_once('"') {
                // Still being written: a path that may have spaces in it.
                None => Asking::File(quoted.to_owned()),
                // Closed, and the lines after it are what is asked.
                Some((path, tail)) => match tail.strip_prefix(':') {
                    Some(typed) if !path.is_empty() && lines(typed) => Asking::Line {
                        path: path.replace('\\', "/"),
                        typed: typed.to_owned(),
                    },
                    _ => return None,
                },
            }
        } else if rest.contains(char::is_whitespace) {
            return None;
        } else {
            match rest.rsplit_once(':') {
                Some((path, tail)) if !path.is_empty() && lines(tail) => Asking::Line {
                    path: path.replace('\\', "/"),
                    typed: tail.to_owned(),
                },
                _ => Asking::File(rest.to_owned()),
            }
        };
        Some(Mentioning { at, asking })
    })
}

/// How many lines of a file the menu of lines offers at most.
pub(crate) const MAX_LINES_OFFERED: usize = 60;

/// Whether a line starts something a reference is likely to point at: a heading, a function, a
/// type.
fn is_landmark(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with('#')
        || [
            "fn ",
            "pub ",
            "struct ",
            "enum ",
            "impl ",
            "trait ",
            "mod ",
            "class ",
            "def ",
            "function ",
            "export ",
            "interface ",
            "type ",
            "const ",
            "async ",
            "func ",
            "public ",
            "private ",
        ]
        .iter()
        .any(|start| line.starts_with(start))
}

/// The lines, counted from 1, that the menu of lines offers for what is `typed` after the
/// colon: the lines whose number starts with it when it is a number, the lines that hold it
/// when it is words, and with nothing typed the landmarks of the file, or its first lines
/// when it has none.
pub(crate) fn offered_lines(lines: &[&str], typed: &str) -> Vec<usize> {
    let typed = typed.trim();
    let mut out: Vec<usize> = if typed.is_empty() {
        let landmarks: Vec<usize> = (0..lines.len())
            .filter(|&at| is_landmark(lines[at]))
            .map(|at| at + 1)
            .collect();
        if landmarks.is_empty() {
            (0..lines.len())
                .filter(|&at| !lines[at].trim().is_empty())
                .map(|at| at + 1)
                .collect()
        } else {
            landmarks
        }
    } else if typed
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'-')
    {
        let number = typed.split('-').next().unwrap_or_default();
        (1..=lines.len())
            .filter(|line| line.to_string().starts_with(number))
            .collect()
    } else {
        let wanted = typed.to_lowercase();
        let mut found: Vec<(usize, usize)> = (0..lines.len())
            .filter_map(|at| {
                let place = lines[at].to_lowercase().find(&wanted)?;
                Some((place, at + 1))
            })
            .collect();
        found.sort_by_key(|&(place, line)| (place, line));
        found.into_iter().map(|(_, line)| line).collect()
    };
    out.truncate(MAX_LINES_OFFERED);
    out
}

/// The file a path typed after an `@` names, among `paths` of the picker, which are sorted and
/// have `/` between their parts. A path that is exact is that file; failing that the one that
/// differs only in case, which a file system that does not tell cases apart means; failing
/// that the only file that ends with it, as `main.rs` or `src/main.rs` do when they are enough.
pub(crate) fn mention_path<'a>(typed: &str, paths: &'a [Arc<str>]) -> Option<&'a str> {
    let typed = typed.trim_start_matches("./");
    if let Ok(at) = paths.binary_search_by(|path| (**path).cmp(typed)) {
        return Some(&paths[at]);
    }
    let lower = typed.to_lowercase();
    if let Some(path) = paths.iter().find(|path| path.to_lowercase() == lower) {
        return Some(path);
    }
    let tail = format!("/{lower}");
    let mut ends = paths
        .iter()
        .filter(|path| path.to_lowercase().ends_with(&tail));
    let only = ends.next()?;
    ends.next().is_none().then_some(&**only)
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

    #[test]
    fn a_mention_being_typed_is_told_from_the_text_before_the_cursor() {
        let at = |before: &str| mentioning(before).map(|found| (found.at, found.asking));
        assert_eq!(at("@"), Some((0, Asking::File(String::new()))));
        assert_eq!(
            at("fix @src/ma"),
            Some((4, Asking::File("src/ma".to_owned())))
        );
        assert_eq!(
            at("fix @src/main.rs:"),
            Some((
                4,
                Asking::Line {
                    path: "src/main.rs".to_owned(),
                    typed: String::new()
                }
            ))
        );
        assert_eq!(
            at("see @a.rs:4"),
            Some((
                4,
                Asking::Line {
                    path: "a.rs".to_owned(),
                    typed: "4".to_owned()
                }
            ))
        );
        assert_eq!(
            at("see @src\\deep\\a.rs:12-"),
            Some((
                4,
                Asking::Line {
                    path: "src/deep/a.rs".to_owned(),
                    typed: "12-".to_owned()
                }
            ))
        );
    }

    #[test]
    fn nothing_is_asked_for_by_an_address_or_a_finished_mention() {
        assert_eq!(mentioning("mail me@host"), None);
        assert_eq!(mentioning("no at sign"), None);
        assert_eq!(mentioning("@a.rs:4 and then"), None);
        assert_eq!(mentioning("a @ b"), None);
    }

    #[test]
    fn a_quoted_path_then_a_colon_asks_for_a_line() {
        assert_eq!(
            mentioning("@\"my dir/a b\":4").map(|found| found.asking),
            Some(Asking::Line {
                path: "my dir/a b".to_owned(),
                typed: "4".to_owned()
            })
        );
        assert_eq!(mentioning("@\"a b\"x"), None);
    }

    #[test]
    fn a_quoted_mention_may_hold_spaces_until_it_closes() {
        assert_eq!(
            mentioning("@\"my dir/a b").map(|found| found.asking),
            Some(Asking::File("my dir/a b".to_owned()))
        );
        assert_eq!(mentioning("@\"my dir/a b\" tail"), None);
    }

    #[test]
    fn the_lines_offered_follow_what_is_typed() {
        let lines = [
            "# Title",
            "text",
            "",
            "fn one() {",
            "    let a = 1;",
            "}",
            "pub fn two() {",
            "}",
            "tail",
            "tail",
            "tail",
            "end",
        ];
        // Nothing typed: where something starts.
        assert_eq!(offered_lines(&lines, ""), [1, 4, 7]);
        // A number: the lines that start with it.
        assert_eq!(offered_lines(&lines, "1"), [1, 10, 11, 12]);
        assert_eq!(offered_lines(&lines, "7-9"), [7]);
        // Words: the lines that hold them, the earliest in the line first.
        assert_eq!(offered_lines(&lines, "FN"), [4, 7]);
        assert_eq!(offered_lines(&lines, "zzz"), Vec::<usize>::new());
        // A file with no landmark offers its first lines that say something.
        assert_eq!(offered_lines(&["", "a", "b"], ""), [2, 3]);
        let many: Vec<String> = (0..500).map(|n| format!("row {n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(offered_lines(&many, "").len(), MAX_LINES_OFFERED);
    }

    fn picker(paths: &[&str]) -> Vec<Arc<str>> {
        let mut paths: Vec<Arc<str>> = paths.iter().map(|path| Arc::from(*path)).collect();
        paths.sort();
        paths
    }

    #[test]
    fn a_typed_path_names_the_file_it_is_or_the_one_it_ends() {
        let paths = picker(&[
            "src/main.rs",
            "src/lib.rs",
            "docs/Notes.md",
            "web/src/main.rs",
        ]);
        assert_eq!(mention_path("src/main.rs", &paths), Some("src/main.rs"));
        assert_eq!(mention_path("./src/lib.rs", &paths), Some("src/lib.rs"));
        // Another case is the same file, as on a file system that does not tell.
        assert_eq!(mention_path("docs/notes.md", &paths), Some("docs/Notes.md"));
        // The end of a path is enough when only one file has it.
        assert_eq!(mention_path("lib.rs", &paths), Some("src/lib.rs"));
        assert_eq!(mention_path("NOTES.md", &paths), Some("docs/Notes.md"));
        // Two files end with it: it is not told which.
        assert_eq!(mention_path("main.rs", &paths), None);
        assert_eq!(mention_path("missing.rs", &paths), None);
        assert_eq!(
            mention_path("rc/lib.rs", &paths),
            None,
            "a piece of a name is no end"
        );
    }
}
