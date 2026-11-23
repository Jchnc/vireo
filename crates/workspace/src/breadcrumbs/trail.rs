//! What the breadcrumbs show, apart from how it is drawn: the segments of a
//! file's path, the symbols around a position, and how much of the trail
//! fits in the room there is.

use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use vireo_lsp::lsp_types::SymbolKind;

/// Padding left and right of a segment.
const PADDING: f32 = 8.0;
/// Icon and the gap after it.
const ICON: f32 = 17.0;
/// Chevron between two segments, with its margins.
pub(super) const SEPARATOR: f32 = 14.0;
/// The widest a segment grows before its text is cut off.
pub(super) const MAX_SEGMENT: f32 = 280.0;

/// A folder of a file's path, or the file itself when last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PathSegment {
    pub name: String,
    /// The folder or file this segment stands for.
    pub path: PathBuf,
}

/// `base` and the rest of `file` after it, when `file` is under `base`.
fn below<'a>(base: Option<&'a Path>, file: &'a Path) -> Option<(&'a Path, &'a Path)> {
    base.and_then(|base| Some((base, file.strip_prefix(base).ok()?)))
}

/// The segments of `file`'s path: the folders below `root` and the file.
/// A file outside `root` starts from `~` when it is under `home`, and shows
/// its whole path otherwise.
pub(super) fn path_segments(
    root: Option<&Path>,
    home: Option<&Path>,
    file: &Path,
) -> Vec<PathSegment> {
    let mut segments = Vec::new();
    let (mut walked, rest) = if let Some((root, rest)) = below(root, file) {
        (root.to_path_buf(), rest)
    } else if let Some((home, rest)) = below(home, file) {
        segments.push(PathSegment {
            name: "~".to_owned(),
            path: home.to_path_buf(),
        });
        (home.to_path_buf(), rest)
    } else {
        (PathBuf::new(), file)
    };
    let mut parts = rest.components().peekable();
    while let Some(part) = parts.next() {
        walked.push(part);
        match part {
            Component::RootDir | Component::CurDir => continue,
            // `C:` alone means the current folder of that drive: the root
            // that follows belongs to it.
            Component::Prefix(_) if parts.peek() == Some(&Component::RootDir) => {
                walked.push(Component::RootDir);
                parts.next();
            }
            _ => {}
        }
        segments.push(PathSegment {
            name: part.as_os_str().to_string_lossy().into_owned(),
            path: walked.clone(),
        });
    }
    segments
}

/// A symbol of the outline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    pub kind: SymbolKind,
    /// Byte offsets of everything the symbol spans.
    pub scope: Range<usize>,
    /// Where the symbol sits in the list it came from.
    pub index: usize,
}

/// The symbols of a document, ordered and nested, for finding the ones
/// around a position.
#[derive(Debug, Default)]
pub(crate) struct Outline {
    /// By where they start; an outer symbol before the ones inside it.
    entries: Vec<Entry>,
    /// The innermost entry holding each one.
    parents: Vec<Option<usize>>,
}

impl Outline {
    pub(crate) fn new(mut entries: Vec<Entry>) -> Self {
        entries.sort_by(|a, b| {
            (a.scope.start, b.scope.end, a.index).cmp(&(b.scope.start, a.scope.end, b.index))
        });
        let mut parents = Vec::with_capacity(entries.len());
        let mut open: Vec<usize> = Vec::new();
        for (at, entry) in entries.iter().enumerate() {
            // What does not hold this entry has ended; one that overlaps it
            // only partly is no parent either.
            while let Some(&top) = open.last()
                && !(entries[top].scope.start <= entry.scope.start
                    && entry.scope.end <= entries[top].scope.end)
            {
                open.pop();
            }
            parents.push(open.last().copied());
            open.push(at);
        }
        Self { entries, parents }
    }

    /// The symbols holding `offset`, the outermost first. A position just
    /// after a symbol's end still belongs to it, as at the end of a line
    /// closing a block.
    pub(crate) fn enclosing(&self, offset: usize) -> Vec<&Entry> {
        let started = self
            .entries
            .partition_point(|entry| entry.scope.start <= offset);
        // Of the entries that hold the position, the last one is the
        // innermost: later ones start inside it or after it ended.
        let Some(mut at) = self.entries[..started]
            .iter()
            .rposition(|entry| offset <= entry.scope.end)
        else {
            return Vec::new();
        };
        let mut chain = vec![&self.entries[at]];
        while let Some(parent) = self.parents[at] {
            chain.push(&self.entries[parent]);
            at = parent;
        }
        chain.reverse();
        chain
    }
}

/// A small count as a length factor; long labels count as the most.
fn count(n: usize) -> f32 {
    f32::from(u16::try_from(n).unwrap_or(u16::MAX))
}

/// Room a segment takes when its text is `text` wide: the text, padding and
/// the icon in front of it, if any.
pub(super) fn segment_width(text: f32, icon: bool) -> f32 {
    let icon = if icon { ICON } else { 0.0 };
    (text + PADDING + icon).min(MAX_SEGMENT + PADDING + icon)
}

/// The segment a key moves to from `active` among segments `first` to
/// `last`, which are the ones in view; an `active` outside them counts as
/// the nearest one.
pub(super) fn step(active: usize, first: usize, last: usize, forward: bool) -> usize {
    let active = active.clamp(first, last);
    if forward {
        (active + 1).min(last)
    } else {
        active.saturating_sub(1).max(first)
    }
}

/// How many segments, from the left, to leave out so the rest and the
/// ellipsis standing for them fit in `available`. The last one is always
/// kept, cut off by its own width when it alone is too wide.
pub(super) fn hidden_count(widths: &[f32], ellipsis: f32, available: f32) -> usize {
    let total = |from: usize| -> f32 {
        let shown = &widths[from..];
        shown.iter().sum::<f32>() + SEPARATOR * count(shown.len().saturating_sub(1))
    };
    if widths.is_empty() || total(0) <= available {
        return 0;
    }
    (1..widths.len())
        .find(|&hidden| ellipsis + SEPARATOR + total(hidden) <= available)
        .unwrap_or(widths.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(segments: &[PathSegment]) -> Vec<&str> {
        segments.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn a_path_shows_its_folders_below_the_root_and_the_file() {
        let root = Path::new("/work/vireo");
        let file = Path::new("/work/vireo/crates/ui/src/lib.rs");
        let segments = path_segments(Some(root), None, file);
        assert_eq!(names(&segments), ["crates", "ui", "src", "lib.rs"]);
        assert_eq!(segments[1].path, Path::new("/work/vireo/crates/ui"));
        assert_eq!(segments[3].path, file);
    }

    #[test]
    fn a_file_in_the_root_is_a_single_segment() {
        let segments = path_segments(
            Some(Path::new("/work")),
            None,
            Path::new("/work/Cargo.toml"),
        );
        assert_eq!(names(&segments), ["Cargo.toml"]);
    }

    #[test]
    fn a_file_outside_the_root_shows_its_whole_path() {
        let segments = path_segments(Some(Path::new("/work/a")), None, Path::new("/work/b/x.rs"));
        assert_eq!(names(&segments), ["work", "b", "x.rs"]);
        assert_eq!(segments[0].path, Path::new("/work"));
        assert_eq!(segments[1].path, Path::new("/work/b"));
        assert_eq!(
            names(&path_segments(None, None, Path::new("/work/b/x.rs"))),
            ["work", "b", "x.rs"]
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_keeps_its_root() {
        let segments = path_segments(None, None, Path::new(r"F:\Dev\main.rs"));
        assert_eq!(names(&segments), ["F:", "Dev", "main.rs"]);
        assert_eq!(segments[0].path, Path::new(r"F:\"));
        assert_eq!(segments[1].path, Path::new(r"F:\Dev"));
        let inside = path_segments(
            Some(Path::new(r"F:\Dev")),
            None,
            Path::new(r"F:\Dev\src\main.rs"),
        );
        assert_eq!(names(&inside), ["src", "main.rs"]);
        assert_eq!(inside[0].path, Path::new(r"F:\Dev\src"));
    }

    fn entry(name: &str, scope: Range<usize>, index: usize) -> Entry {
        Entry {
            name: name.to_owned(),
            kind: SymbolKind::FUNCTION,
            scope,
            index,
        }
    }

    fn chain(outline: &Outline, offset: usize) -> Vec<&str> {
        outline
            .enclosing(offset)
            .into_iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    fn sample() -> Outline {
        // Deliberately out of order.
        Outline::new(vec![
            entry("area", 20..60, 1),
            entry("Shape", 0..100, 0),
            entry("inner", 30..50, 2),
            entry("deep", 35..45, 3),
            entry("perimeter", 62..90, 4),
            entry("main", 110..140, 5),
        ])
    }

    #[test]
    fn the_symbols_around_a_position_run_from_outermost_to_innermost() {
        let outline = sample();
        assert_eq!(chain(&outline, 40), ["Shape", "area", "inner", "deep"]);
        assert_eq!(chain(&outline, 55), ["Shape", "area"]);
        assert_eq!(chain(&outline, 70), ["Shape", "perimeter"]);
        assert_eq!(chain(&outline, 5), ["Shape"]);
        assert_eq!(chain(&outline, 120), ["main"]);
    }

    #[test]
    fn positions_between_symbols_have_no_chain_below_the_top() {
        let outline = sample();
        let none = Vec::<&str>::new();
        assert_eq!(chain(&outline, 105), none);
        assert_eq!(chain(&outline, 500), none);
        assert_eq!(chain(&Outline::default(), 3), none);
    }

    #[test]
    fn the_end_of_a_symbol_still_belongs_to_it() {
        let outline = sample();
        assert_eq!(chain(&outline, 100), ["Shape"]);
        assert_eq!(chain(&outline, 45), ["Shape", "area", "inner", "deep"]);
        // A sibling starting right there takes over.
        let touching = Outline::new(vec![entry("a", 0..10, 0), entry("b", 10..20, 1)]);
        assert_eq!(chain(&touching, 10), ["b"]);
        assert_eq!(chain(&touching, 9), ["a"]);
    }

    #[test]
    fn overlapping_symbols_do_not_nest() {
        let outline = Outline::new(vec![entry("a", 0..20, 0), entry("b", 10..30, 1)]);
        assert_eq!(chain(&outline, 15), ["b"]);
        assert_eq!(chain(&outline, 5), ["a"]);
    }

    #[test]
    fn entries_keep_their_place_in_the_original_list() {
        let outline = sample();
        let indices: Vec<_> = outline.enclosing(40).iter().map(|e| e.index).collect();
        assert_eq!(indices, [0, 1, 2, 3]);
    }

    #[test]
    fn identical_scopes_nest_in_list_order() {
        let outline = Outline::new(vec![entry("outer", 0..5, 0), entry("same", 0..5, 1)]);
        assert_eq!(chain(&outline, 2), ["outer", "same"]);
    }

    #[test]
    fn keys_step_between_the_segments_in_view() {
        assert_eq!(step(3, 1, 5, true), 4);
        assert_eq!(step(5, 1, 5, true), 5);
        assert_eq!(step(3, 1, 5, false), 2);
        assert_eq!(step(1, 1, 5, false), 1);
        // From the last segment, which `usize::MAX` stands for.
        assert_eq!(step(usize::MAX, 1, 5, false), 4);
        // From a segment that was hidden since.
        assert_eq!(step(0, 2, 5, true), 3);
    }

    #[test]
    fn wide_names_are_capped() {
        assert!(segment_width(40.0, true) > segment_width(40.0, false));
        assert!(segment_width(3300.0, false) <= MAX_SEGMENT + PADDING);
    }

    #[test]
    fn nothing_is_hidden_while_everything_fits() {
        assert_eq!(hidden_count(&[50.0, 50.0], 12.0, 200.0), 0);
        assert_eq!(hidden_count(&[], 12.0, 10.0), 0);
        // Exactly the room needed.
        assert_eq!(
            hidden_count(&[50.0, 50.0], 12.0, 50.0 + SEPARATOR + 50.0),
            0
        );
    }

    #[test]
    fn the_left_is_cut_first_and_the_ellipsis_takes_room() {
        let widths = [60.0, 60.0, 60.0, 60.0];
        // Three segments and two separators fit, the ellipsis does not.
        let all_but_first = 3.0 * 60.0 + 2.0 * SEPARATOR;
        assert_eq!(hidden_count(&widths, 12.0, all_but_first), 2);
        assert_eq!(
            hidden_count(&widths, 12.0, all_but_first + 12.0 + SEPARATOR),
            1
        );
    }

    #[test]
    fn the_last_segment_is_always_kept() {
        assert_eq!(hidden_count(&[60.0, 60.0, 400.0], 12.0, 100.0), 2);
        assert_eq!(hidden_count(&[400.0], 12.0, 100.0), 0);
    }

    #[test]
    fn files_under_home_start_from_a_tilde() {
        let home = Path::new("/home/me");
        let segments = path_segments(
            Some(Path::new("/work")),
            Some(home),
            Path::new("/home/me/.config/vireo/settings.json"),
        );
        assert_eq!(names(&segments), ["~", ".config", "vireo", "settings.json"]);
        assert_eq!(segments[0].path, home);
        let inside = path_segments(
            Some(Path::new("/home/me/work")),
            Some(home),
            Path::new("/home/me/work/a.rs"),
        );
        assert_eq!(names(&inside), ["a.rs"]);
    }
}
