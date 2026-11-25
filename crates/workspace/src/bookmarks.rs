//! Bookmarks: lines the person marked to come back to, each with a label if
//! they gave it one.
//!
//! The model keeps them by file and line and knows nothing of windows.
//! Edits move a bookmark with its line, because the editor follows them and
//! tells where each line went; a line that was rewritten is found again by
//! its text, which each bookmark keeps, and that is also how a bookmark
//! finds its line again after the file changed on disk or between runs.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

mod saved;

pub(crate) use saved::SavedBookmarks;

/// How many bookmarks a folder keeps, across its files.
pub(crate) const MAX_PER_FOLDER: usize = 500;

/// The longest label, in characters.
pub(crate) const MAX_LABEL: usize = 80;

/// How much of a line's text is kept to find the line by.
const ANCHOR_CHARS: usize = 100;

/// The fewest characters a line needs to be found by its text: a line such as
/// `}` is too common to say where a bookmark went.
const MIN_ANCHOR_CHARS: usize = 4;

/// How many lines either side of where it was a bookmark looks for its text.
const SEARCH_LINES: usize = 2000;

/// A bookmarked line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Bookmark {
    /// The line, counted from zero.
    pub line: usize,
    /// What the person called it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The text of the line when it was last known to be this one, which
    /// finds it again where the lines were rewritten or moved.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
}

impl Bookmark {
    /// A bookmark of `line`, whose text is `text`.
    pub(crate) fn new(line: usize, text: &str) -> Self {
        Self {
            line,
            label: None,
            text: anchor_of(text),
        }
    }

    /// This bookmark, on `line`, which has the text `text`.
    #[must_use]
    pub(crate) fn moved(&self, line: usize, text: &str) -> Self {
        Self {
            line,
            text: anchor_of(text),
            label: self.label.clone(),
        }
    }
}

/// What kept of `line` finds it again: its words without the indentation,
/// cut short.
pub(crate) fn anchor_of(line: &str) -> String {
    line.trim().chars().take(ANCHOR_CHARS).collect()
}

/// A label as it is kept: trimmed and cut short, or `None` when empty.
pub(crate) fn clean_label(label: &str) -> Option<String> {
    let label: String = label.trim().chars().take(MAX_LABEL).collect();
    (!label.is_empty()).then_some(label)
}

/// What toggling a bookmark did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Toggled {
    Added,
    Removed,
}

/// Where in the files a bookmark is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub path: PathBuf,
    pub line: usize,
}

/// The bookmarks of the files that are open or were, in the order of their
/// paths and lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Bookmarks {
    files: BTreeMap<PathBuf, Vec<Bookmark>>,
}

impl Bookmarks {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// How many bookmarks there are.
    pub(crate) fn len(&self) -> usize {
        self.files.values().map(Vec::len).sum()
    }

    /// The files that have bookmarks.
    pub(crate) fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }

    /// The bookmarks of `path`, by line.
    pub(crate) fn of(&self, path: &Path) -> &[Bookmark] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// Every bookmark with its file, in order.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&Path, &Bookmark)> {
        self.files
            .iter()
            .flat_map(|(path, marks)| marks.iter().map(move |mark| (path.as_path(), mark)))
    }

    /// The bookmark on `line` of `path`.
    pub(crate) fn at(&self, path: &Path, line: usize) -> Option<&Bookmark> {
        self.of(path).iter().find(|mark| mark.line == line)
    }

    /// Puts a bookmark on `line` of `path`, whose text is `text`, or takes
    /// the one there away. A folder at its limit takes no more.
    pub(crate) fn toggle(&mut self, path: &Path, line: usize, text: &str) -> Option<Toggled> {
        if self.remove(path, line) {
            return Some(Toggled::Removed);
        }
        if self.len() >= MAX_PER_FOLDER {
            return None;
        }
        self.put(path, Bookmark::new(line, text));
        Some(Toggled::Added)
    }

    /// Keeps `bookmark` in `path`, replacing the one on its line.
    pub(crate) fn put(&mut self, path: &Path, bookmark: Bookmark) {
        let marks = self.files.entry(path.to_path_buf()).or_default();
        match marks.binary_search_by_key(&bookmark.line, |mark| mark.line) {
            Ok(at) => marks[at] = bookmark,
            Err(at) => marks.insert(at, bookmark),
        }
    }

    /// Takes the bookmark on `line` of `path` away; whether there was one.
    pub(crate) fn remove(&mut self, path: &Path, line: usize) -> bool {
        let Some(marks) = self.files.get_mut(path) else {
            return false;
        };
        let Some(at) = marks.iter().position(|mark| mark.line == line) else {
            return false;
        };
        marks.remove(at);
        if marks.is_empty() {
            self.files.remove(path);
        }
        true
    }

    /// Names the bookmark on `line` of `path`, or leaves it unnamed when
    /// `label` is empty; whether there is such a bookmark.
    pub(crate) fn set_label(&mut self, path: &Path, line: usize, label: &str) -> bool {
        let Some(mark) = self
            .files
            .get_mut(path)
            .and_then(|marks| marks.iter_mut().find(|mark| mark.line == line))
        else {
            return false;
        };
        mark.label = clean_label(label);
        true
    }

    /// Takes the bookmarks of `path` away; whether there were any.
    pub(crate) fn clear_file(&mut self, path: &Path) -> bool {
        self.files.remove(path).is_some()
    }

    /// Takes every bookmark away; whether there were any.
    pub(crate) fn clear(&mut self) -> bool {
        let had = !self.files.is_empty();
        self.files.clear();
        had
    }

    /// Replaces the bookmarks of `path`, sorted and one to a line.
    pub(crate) fn replace_file(&mut self, path: &Path, mut marks: Vec<Bookmark>) {
        marks.sort_by_key(|mark| mark.line);
        marks.dedup_by_key(|mark| mark.line);
        if marks.is_empty() {
            self.files.remove(path);
        } else {
            self.files.insert(path.to_path_buf(), marks);
        }
    }

    /// Replaces each bookmark of `path` by what `settle` makes of it, and
    /// takes away those it makes nothing of. Two that end on one line leave
    /// the first. Whether anything changed.
    pub(crate) fn retarget(
        &mut self,
        path: &Path,
        settle: impl FnMut(&Bookmark) -> Option<Bookmark>,
    ) -> bool {
        let before = self.of(path).to_vec();
        let moved: Vec<Bookmark> = before.iter().filter_map(settle).collect();
        self.replace_file(path, moved);
        self.of(path) != before.as_slice()
    }

    /// Keeps the bookmarks of the files `keep` says to, and no others.
    pub(crate) fn retain_files(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        self.files.retain(|path, _| keep(path));
    }

    /// The bookmarks of the files inside `folder`.
    pub(crate) fn within(&self, folder: &Path) -> Self {
        Self {
            files: self
                .files
                .iter()
                .filter(|(path, _)| path.starts_with(folder))
                .map(|(path, marks)| (path.clone(), marks.clone()))
                .collect(),
        }
    }

    /// Takes in the bookmarks of `other`, which win over those on the same line.
    pub(crate) fn absorb(&mut self, other: Self) {
        for (path, marks) in other.files {
            for mark in marks {
                self.put(&path, mark);
            }
        }
    }

    /// The first bookmark after the line `line` of `path`, wrapping from the
    /// last bookmark to the first; the one the position is on when it is the
    /// only one.
    pub(crate) fn next(&self, path: &Path, line: usize) -> Option<Place> {
        let mut after = self
            .all()
            .filter(|(file, mark)| (*file, mark.line) > (path, line));
        after.next().or_else(|| self.all().next()).map(place_of)
    }

    /// The last bookmark before the line `line` of `path`, wrapping from the
    /// first bookmark to the last.
    pub(crate) fn previous(&self, path: &Path, line: usize) -> Option<Place> {
        let before = self
            .all()
            .take_while(|(file, mark)| (*file, mark.line) < (path, line))
            .last();
        before.or_else(|| self.all().last()).map(place_of)
    }
}

fn place_of((path, mark): (&Path, &Bookmark)) -> Place {
    Place {
        path: path.to_path_buf(),
        line: mark.line,
    }
}

/// The line, among the `line_count` of a text, that has the text `text`,
/// nearest to `hint`, and an earlier one before a later one. `line_text`
/// reads a line. Nothing when the text is too short to tell lines apart.
pub(crate) fn find_anchor(
    text: &str,
    hint: usize,
    line_count: usize,
    line_text: impl Fn(usize) -> String,
) -> Option<usize> {
    if text.chars().count() < MIN_ANCHOR_CHARS || line_count == 0 {
        return None;
    }
    let hint = hint.min(line_count - 1);
    let is_it = |line: usize| anchor_of(&line_text(line)) == text;
    if is_it(hint) {
        return Some(hint);
    }
    (1..=SEARCH_LINES).find_map(|distance| {
        let above = hint.checked_sub(distance).filter(|line| is_it(*line));
        above.or_else(|| Some(hint + distance).filter(|line| *line < line_count && is_it(*line)))
    })
}

/// Where a bookmark of line `was` is in a text that was read again: where
/// its text is, nearest to where it was; else the line number it had when
/// there is such a line, as a bookmark outlives text it cannot be found in.
pub(crate) fn reanchor(
    mark: &Bookmark,
    line_count: usize,
    line_text: impl Fn(usize) -> String,
) -> Option<usize> {
    let last = line_count.checked_sub(1)?;
    find_anchor(&mark.text, mark.line, line_count, line_text).or(Some(mark.line.min(last)))
}

/// The label a list shows for a bookmark: its own, or the text of its line.
pub(crate) fn caption<'a>(mark: &'a Bookmark, text: &'a str) -> &'a str {
    mark.label.as_deref().unwrap_or(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> PathBuf {
        PathBuf::from(name)
    }

    fn marks(lines: &[usize]) -> Vec<Bookmark> {
        lines.iter().map(|line| Bookmark::new(*line, "")).collect()
    }

    fn lines_of(bookmarks: &Bookmarks, file: &str) -> Vec<usize> {
        bookmarks
            .of(&path(file))
            .iter()
            .map(|mark| mark.line)
            .collect()
    }

    fn text_of(lines: &'static [&'static str]) -> impl Fn(usize) -> String {
        move |line| lines[line].to_owned()
    }

    #[test]
    fn toggling_puts_a_bookmark_on_a_line_and_takes_it_away() {
        let mut bookmarks = Bookmarks::default();
        let file = path("a.rs");
        assert_eq!(
            bookmarks.toggle(&file, 5, "  let x = 1;"),
            Some(Toggled::Added)
        );
        assert_eq!(
            bookmarks.at(&file, 5).map(|m| m.text.as_str()),
            Some("let x = 1;")
        );
        assert_eq!(bookmarks.toggle(&file, 2, "a"), Some(Toggled::Added));
        assert_eq!(lines_of(&bookmarks, "a.rs"), [2, 5]);
        assert_eq!(bookmarks.toggle(&file, 5, "x"), Some(Toggled::Removed));
        assert_eq!(bookmarks.toggle(&file, 2, "x"), Some(Toggled::Removed));
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn a_folder_at_its_limit_takes_no_more() {
        let mut bookmarks = Bookmarks::default();
        let file = path("a.rs");
        for line in 0..MAX_PER_FOLDER {
            bookmarks.toggle(&file, line, "");
        }
        assert_eq!(bookmarks.len(), MAX_PER_FOLDER);
        assert_eq!(bookmarks.toggle(&file, MAX_PER_FOLDER, ""), None);
        // One may still be taken away.
        assert_eq!(bookmarks.toggle(&file, 3, ""), Some(Toggled::Removed));
    }

    #[test]
    fn a_label_is_trimmed_cut_short_and_cleared_by_an_empty_one() {
        let mut bookmarks = Bookmarks::default();
        let file = path("a.rs");
        assert!(!bookmarks.set_label(&file, 1, "x"));
        bookmarks.toggle(&file, 1, "code");
        assert!(bookmarks.set_label(&file, 1, "  entry point  "));
        assert_eq!(
            bookmarks.at(&file, 1).and_then(|m| m.label.as_deref()),
            Some("entry point")
        );
        bookmarks.set_label(&file, 1, &"x".repeat(200));
        assert_eq!(
            bookmarks
                .at(&file, 1)
                .and_then(|m| m.label.as_ref())
                .map(|l| l.chars().count()),
            Some(MAX_LABEL)
        );
        bookmarks.set_label(&file, 1, "   ");
        assert_eq!(bookmarks.at(&file, 1).and_then(|m| m.label.as_ref()), None);
    }

    #[test]
    fn clearing_takes_a_file_or_everything() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(&path("a.rs"), marks(&[1, 2]));
        bookmarks.replace_file(&path("b.rs"), marks(&[7]));
        assert!(bookmarks.clear_file(&path("a.rs")));
        assert!(!bookmarks.clear_file(&path("a.rs")));
        assert_eq!(bookmarks.len(), 1);
        assert!(bookmarks.clear());
        assert!(!bookmarks.clear());
    }

    #[test]
    fn replacing_a_file_sorts_and_keeps_one_bookmark_to_a_line() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(&path("a.rs"), marks(&[9, 3, 9, 1]));
        assert_eq!(lines_of(&bookmarks, "a.rs"), [1, 3, 9]);
        bookmarks.replace_file(&path("a.rs"), Vec::new());
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn bookmarks_follow_their_lines_and_are_dropped_with_them() {
        let mut bookmarks = Bookmarks::default();
        let file = path("a.rs");
        bookmarks.replace_file(&file, marks(&[2, 5, 8]));
        // Two lines were added above line 4, and line 8 was deleted.
        let changed = bookmarks.retarget(&file, |mark| match mark.line {
            8 => None,
            line if line > 4 => Some(mark.moved(line + 2, &mark.text)),
            _ => Some(mark.clone()),
        });
        assert!(changed);
        assert_eq!(lines_of(&bookmarks, "a.rs"), [2, 7]);
        // Nothing moved: nothing changed.
        assert!(!bookmarks.retarget(&file, |mark| Some(mark.clone())));
        // Another file is left alone.
        assert!(!bookmarks.retarget(&path("b.rs"), |_| None));
        // A bookmark that moved keeps its label and takes the text of its new line.
        bookmarks.set_label(&file, 2, "first");
        bookmarks.retarget(&file, |mark| Some(mark.moved(mark.line + 1, "  new text ")));
        let moved = bookmarks.at(&file, 3).expect("moved");
        assert_eq!(moved.label.as_deref(), Some("first"));
        assert_eq!(moved.text, "new text");
    }

    #[test]
    fn two_bookmarks_that_meet_leave_the_first() {
        let mut bookmarks = Bookmarks::default();
        let file = path("a.rs");
        bookmarks.replace_file(&file, marks(&[3, 4]));
        bookmarks.set_label(&file, 3, "keep");
        bookmarks.retarget(&file, |mark| Some(mark.moved(3, "")));
        assert_eq!(bookmarks.len(), 1);
        assert_eq!(
            bookmarks.at(&file, 3).and_then(|m| m.label.as_deref()),
            Some("keep")
        );
    }

    #[test]
    fn next_and_previous_go_round_through_the_files() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(&path("a.rs"), marks(&[2, 6]));
        bookmarks.replace_file(&path("b.rs"), marks(&[4]));
        let at = |file: &str, line: usize| Place {
            path: path(file),
            line,
        };
        assert_eq!(bookmarks.next(&path("a.rs"), 0), Some(at("a.rs", 2)));
        assert_eq!(bookmarks.next(&path("a.rs"), 2), Some(at("a.rs", 6)));
        assert_eq!(bookmarks.next(&path("a.rs"), 6), Some(at("b.rs", 4)));
        assert_eq!(bookmarks.next(&path("b.rs"), 4), Some(at("a.rs", 2)));
        assert_eq!(bookmarks.next(&path("c.rs"), 0), Some(at("a.rs", 2)));
        assert_eq!(bookmarks.previous(&path("b.rs"), 4), Some(at("a.rs", 6)));
        assert_eq!(bookmarks.previous(&path("a.rs"), 6), Some(at("a.rs", 2)));
        assert_eq!(bookmarks.previous(&path("a.rs"), 2), Some(at("b.rs", 4)));
        assert_eq!(bookmarks.previous(&path("a.rs"), 3), Some(at("a.rs", 2)));
        assert_eq!(Bookmarks::default().next(&path("a.rs"), 0), None);
        assert_eq!(Bookmarks::default().previous(&path("a.rs"), 0), None);
    }

    #[test]
    fn the_only_bookmark_is_its_own_next_and_previous() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(&path("a.rs"), marks(&[3]));
        let here = Place {
            path: path("a.rs"),
            line: 3,
        };
        assert_eq!(bookmarks.next(&path("a.rs"), 3), Some(here.clone()));
        assert_eq!(bookmarks.previous(&path("a.rs"), 3), Some(here));
    }

    #[test]
    fn a_folder_keeps_the_bookmarks_of_its_own_files() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.replace_file(&path("/work/a/x.rs"), marks(&[1]));
        bookmarks.replace_file(&path("/work/b/y.rs"), marks(&[2]));
        let own = bookmarks.within(&path("/work/a"));
        assert_eq!(own.len(), 1);
        assert!(own.at(&path("/work/a/x.rs"), 1).is_some());
        bookmarks.retain_files(|file| file.starts_with("/work/b"));
        assert_eq!(
            bookmarks.files().collect::<Vec<_>>(),
            [Path::new("/work/b/y.rs")]
        );
        bookmarks.absorb(own);
        assert_eq!(bookmarks.len(), 2);
    }

    #[test]
    fn the_text_of_a_line_is_its_words_cut_short() {
        assert_eq!(anchor_of("    let x = 1;   "), "let x = 1;");
        assert_eq!(anchor_of(&"y".repeat(300)).chars().count(), ANCHOR_CHARS);
        assert_eq!(anchor_of("   "), "");
    }

    const FILE: &[&str] = &[
        "fn main() {",
        "    let value = compute();",
        "    println!(\"{value}\");",
        "}",
        "",
        "fn compute() -> u32 {",
        "    42",
        "}",
    ];

    #[test]
    fn a_line_is_found_by_its_text_nearest_to_where_it_was() {
        let text = text_of(FILE);
        assert_eq!(
            find_anchor("fn compute() -> u32 {", 5, FILE.len(), &text),
            Some(5)
        );
        // The text moved up two lines and down one.
        assert_eq!(
            find_anchor("fn compute() -> u32 {", 7, FILE.len(), &text),
            Some(5)
        );
        assert_eq!(
            find_anchor("fn compute() -> u32 {", 0, FILE.len(), &text),
            Some(5)
        );
        assert_eq!(
            find_anchor("let value = compute();", 4, FILE.len(), &text),
            Some(1)
        );
        assert_eq!(find_anchor("it is gone", 4, FILE.len(), &text), None);
    }

    #[test]
    fn a_line_too_short_to_tell_apart_is_not_searched_for() {
        let text = text_of(FILE);
        assert_eq!(find_anchor("}", 3, FILE.len(), &text), None);
        assert_eq!(find_anchor("42", 6, FILE.len(), &text), None);
        assert_eq!(find_anchor("", 0, FILE.len(), &text), None);
        assert_eq!(find_anchor("fn main() {", 0, 0, &text), None);
    }

    #[test]
    fn the_nearer_of_two_equal_lines_wins_and_the_earlier_between_equals() {
        const TWICE: &[&str] = &[
            "same line",
            "x",
            "x",
            "x",
            "same line",
            "x",
            "x",
            "same line",
        ];
        let text = text_of(TWICE);
        assert_eq!(find_anchor("same line", 3, TWICE.len(), &text), Some(4));
        assert_eq!(find_anchor("same line", 6, TWICE.len(), &text), Some(7));
        // As far above as below: the earlier.
        assert_eq!(find_anchor("same line", 2, TWICE.len(), &text), Some(0));
    }

    #[test]
    fn a_bookmark_of_a_text_read_again_finds_its_line_or_keeps_its_number() {
        let text = text_of(FILE);
        let mut mark = Bookmark::new(1, "    let value = compute();");
        // The text is where it was.
        assert_eq!(reanchor(&mark, FILE.len(), &text), Some(1));
        // It moved.
        mark.line = 4;
        assert_eq!(reanchor(&mark, FILE.len(), &text), Some(1));
        // It is gone, so the number stays, within the text.
        let gone = Bookmark::new(6, "something else entirely");
        assert_eq!(reanchor(&gone, FILE.len(), &text), Some(6));
        let beyond = Bookmark::new(60, "something else entirely");
        assert_eq!(reanchor(&beyond, FILE.len(), &text), Some(7));
        // A line that is too short to find keeps its number.
        let brace = Bookmark::new(3, "}");
        assert_eq!(reanchor(&brace, FILE.len(), &text), Some(3));
        assert_eq!(reanchor(&brace, 0, &text), None);
    }

    #[test]
    fn a_list_shows_the_label_or_the_text_of_the_line() {
        let mut mark = Bookmark::new(1, "let x = 1;");
        assert_eq!(caption(&mark, "let x = 1;"), "let x = 1;");
        mark.label = Some("start".into());
        assert_eq!(caption(&mark, "let x = 1;"), "start");
    }

    #[test]
    fn a_bookmark_is_written_without_what_it_lacks() {
        let plain = serde_json::to_string(&Bookmark {
            line: 4,
            label: None,
            text: String::new(),
        })
        .expect("serializes");
        assert_eq!(plain, r#"{"line":4}"#);
        let full: Bookmark =
            serde_json::from_str(r#"{"line":4,"label":"a","text":"b"}"#).expect("reads");
        assert_eq!(full.label.as_deref(), Some("a"));
        let bare: Bookmark = serde_json::from_str(r#"{"line":9}"#).expect("reads");
        assert_eq!(
            bare,
            Bookmark {
                line: 9,
                label: None,
                text: String::new()
            }
        );
    }
}
