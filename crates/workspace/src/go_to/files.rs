//! Files as the picker lists them: the name apart from the folder, with
//! what matched drawn out, and the files used lately.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use vireo_search::{Boost, PathSearch};
use vireo_ui::FileIcon;
use vireo_ui::gpui::assets::IconName;

use super::frecency::Ranked;
use super::list::{Hit, Target};
use super::query::Jump;

/// A relative path split for display, with match highlights as byte ranges
/// into each part.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Parts<'a> {
    pub dir: &'a str,
    pub name: &'a str,
    pub dir_ranges: Vec<Range<usize>>,
    pub name_ranges: Vec<Range<usize>>,
}

// `positions` are sorted character indices into the whole path; the `/`
// between directory and name belongs to neither part.
pub(crate) fn split<'a>(path: &'a str, positions: &[u32]) -> Parts<'a> {
    // A file at the root has no separator in front of its name.
    let (dir, name, name_start) = match path.rsplit_once('/') {
        Some((dir, name)) => (dir, name, dir.chars().count() + 1),
        None => ("", path, 0),
    };
    let dir_chars = name_start.saturating_sub(1);
    let in_dir = positions
        .iter()
        .copied()
        .take_while(|&position| (position as usize) < dir_chars);
    let in_name = positions
        .iter()
        .filter_map(|&position| (position as usize).checked_sub(name_start));

    Parts {
        dir,
        name,
        dir_ranges: byte_ranges(dir, in_dir.map(|position| position as usize)),
        name_ranges: byte_ranges(name, in_name),
    }
}

// Converts sorted character indices into merged byte ranges, so highlights
// stay valid on multi-byte text. Indices past the end are ignored.
pub(crate) fn byte_ranges(
    text: &str,
    positions: impl IntoIterator<Item = usize>,
) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut chars = text.char_indices().enumerate().peekable();
    for position in positions {
        while chars.next_if(|&(index, _)| index < position).is_some() {}
        let Some((_, (start, ch))) = chars.next_if(|&(index, _)| index == position) else {
            continue;
        };
        let end = start + ch.len_utf8();
        match ranges.last_mut() {
            Some(last) if last.end == start => last.end = end,
            _ => ranges.push(start..end),
        }
    }
    ranges
}

// Joined component by component: a plain `join` of the `/`-separated path
// would leave mixed separators on Windows and break path equality.
pub(crate) fn absolute(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

/// The most files one search keeps.
pub(crate) const FILE_LIMIT: usize = 200;

/// The best files for `query`, with how many matched. A query that goes on
/// from the last one only looks at the files that matched it.
pub(crate) fn rank(
    search: &Mutex<PathSearch>,
    query: &str,
    paths: &[Arc<str>],
    boosts: &[Boost],
    root: &Path,
) -> (Vec<Hit>, usize) {
    // A poisoned lock only means a ranking panicked midway; the search
    // starts from every path again when its last query is not a prefix of
    // the next, and a half-updated one never is, so it stays usable.
    let mut search = search.lock().unwrap_or_else(PoisonError::into_inner);
    let found = search.search(query, paths, boosts, FILE_LIMIT);
    let hits = found
        .iter()
        .map(|found| file_hit(root, &paths[found.index], &found.positions, None))
        .collect();
    (hits, search.matched())
}

/// The hit for the file at `path`, relative to `root`, with the characters
/// at `positions` of the path drawn out.
pub(crate) fn file_hit(root: &Path, path: &str, positions: &[u32], jump: Option<Jump>) -> Hit {
    let parts = split(path, positions);
    Hit {
        label_ranges: parts.name_ranges,
        detail_ranges: parts.dir_ranges,
        ..Hit::new(
            Target::File {
                path: absolute(root, path),
                jump,
            },
            FileIcon::of_name(parts.name),
            parts.name.to_owned(),
            parts.dir.to_owned(),
        )
    }
}

/// What was visited in one file: how much, and the best place in it.
#[derive(Default)]
struct Visited<'a> {
    score: f64,
    place: Option<&'a Ranked>,
}

/// The hits for the files and places visited lately, the most visited
/// first. A file shows once, at the place it was left when it has one.
/// Files that are gone, and `skip`, the one being edited, are left out.
pub(crate) fn recent_hits(
    root: &Path,
    paths: &[Arc<str>],
    visits: &[Ranked],
    skip: Option<&str>,
    limit: usize,
) -> Vec<Hit> {
    let mut files: HashMap<&str, Visited<'_>> = HashMap::new();
    for visit in visits {
        if paths
            .binary_search_by(|known| known.as_ref().cmp(visit.path.as_str()))
            .is_err()
        {
            continue;
        }
        let file = files.entry(visit.path.as_str()).or_default();
        file.score += visit.score;
        if visit.line.is_some() && file.place.is_none_or(|best| visit.score > best.score) {
            file.place = Some(visit);
        }
    }
    let mut files: Vec<(&str, Visited<'_>)> = files
        .into_iter()
        .filter(|(path, _)| Some(*path) != skip)
        .collect();
    files.sort_by(|a, b| b.1.score.total_cmp(&a.1.score).then(a.0.cmp(b.0)));
    files
        .into_iter()
        .take(limit)
        .map(|(path, file)| match file.place {
            Some(place) => place_hit(root, path, place),
            None => file_hit(root, path, &[], None),
        })
        .collect()
}

/// A hit that opens the file at `path` where `place` says: `main.rs:42`,
/// then what is there and where the file is.
fn place_hit(root: &Path, path: &str, place: &Ranked) -> Hit {
    let parts = split(path, &[]);
    let line = place.line.unwrap_or(0) as usize;
    let detail = match (place.label.is_empty(), parts.dir.is_empty()) {
        (true, true) => String::new(),
        (true, false) => parts.dir.to_owned(),
        (false, true) => place.label.clone(),
        (false, false) => format!("{} · {}", place.label, parts.dir),
    };
    Hit::new(
        Target::File {
            path: absolute(root, path),
            jump: Some(Jump { line, column: 0 }),
        },
        IconName::MapPin,
        format!("{}:{}", parts.name, line + 1),
        detail,
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn none() -> Vec<Range<usize>> {
        Vec::new()
    }

    #[test]
    fn splits_matches_between_name_and_directory() {
        // "src/main.rs": s r c / m a i n . r s -> highlight "rc" and "ai".
        let parts = split("src/main.rs", &[1, 2, 5, 6]);
        assert_eq!(parts.dir, "src");
        assert_eq!(parts.name, "main.rs");
        assert_eq!(parts.dir_ranges, vec![1..3]);
        assert_eq!(parts.name_ranges, vec![1..3]);
    }

    #[test]
    fn a_match_on_the_separator_is_dropped() {
        let parts = split("a/b", &[1, 2]);
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..1]);
    }

    #[test]
    fn path_without_directory_has_an_empty_dir() {
        let parts = split("lib.rs", &[0, 1]);
        assert_eq!(parts.dir, "");
        assert_eq!(parts.name, "lib.rs");
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..2]);
    }

    #[test]
    fn nested_directories_stay_together() {
        let parts = split("a/b/c.rs", &[0, 2, 4]);
        assert_eq!(parts.dir, "a/b");
        assert_eq!(parts.dir_ranges, vec![0..1, 2..3]);
        assert_eq!(parts.name_ranges, vec![0..1]);
    }

    #[test]
    fn character_indices_become_byte_offsets() {
        // 日 and 本 take three bytes each, ñ two.
        assert_eq!(byte_ranges("日本ñx", [1, 2]), vec![3..8]);
        assert_eq!(byte_ranges("日本ñx", [0, 3]), vec![0..3, 8..9]);
    }

    #[test]
    fn unicode_paths_split_on_character_positions() {
        // Characters: 日 本 語 / ñ a n d ú . r s
        let parts = split("日本語/ñandú.rs", &[4, 5, 6, 7, 8]);
        assert_eq!(parts.dir, "日本語");
        assert_eq!(parts.dir_ranges, none());
        assert_eq!(parts.name_ranges, vec![0..7]);
    }

    #[test]
    fn out_of_range_positions_are_ignored() {
        assert_eq!(byte_ranges("ab", [1, 7]), vec![1..2]);
        assert_eq!(split("ab", &[9]).name_ranges, none());
    }

    #[test]
    fn joins_relative_paths_with_native_separators() {
        let root = Path::new("project");
        let expected: PathBuf = ["project", "src", "main.rs"].iter().collect();
        assert_eq!(absolute(root, "src/main.rs"), expected);
    }

    fn visit(path: &str, line: Option<u32>, label: &str, score: f64) -> Ranked {
        Ranked {
            path: path.to_owned(),
            line,
            label: label.to_owned(),
            score,
        }
    }

    fn known() -> Vec<Arc<str>> {
        ["README.md", "src/lib.rs", "src/main.rs"]
            .iter()
            .map(|path| Arc::from(*path))
            .collect()
    }

    #[test]
    fn a_hit_shows_the_name_and_the_folder_with_the_match_in_each() {
        let hit = file_hit(Path::new("p"), "src/main.rs", &[1, 5], None);
        assert_eq!(hit.label, "main.rs");
        assert_eq!(hit.detail, "src");
        assert_eq!(hit.label_ranges, vec![1..2]);
        assert_eq!(hit.detail_ranges, vec![1..2]);
    }

    #[test]
    fn recent_files_come_most_visited_first_without_the_one_being_edited() {
        let visits = [
            visit("src/lib.rs", None, "", 3.0),
            visit("src/main.rs", None, "", 2.0),
            visit("README.md", None, "", 1.0),
            visit("gone.rs", None, "", 9.0),
        ];
        let hits = recent_hits(Path::new("p"), &known(), &visits, Some("src/lib.rs"), 10);
        let names: Vec<_> = hits.iter().map(|hit| hit.label.as_ref()).collect();
        assert_eq!(names, ["main.rs", "README.md"]);
        assert_eq!(
            recent_hits(Path::new("p"), &known(), &visits, None, 1).len(),
            1
        );
    }

    #[test]
    fn a_file_left_at_a_place_is_offered_there() {
        let visits = [
            visit("src/main.rs", None, "", 2.0),
            visit("src/main.rs", Some(41), "function parse", 1.0),
            visit("src/main.rs", Some(7), "function run", 0.5),
        ];
        let hits = recent_hits(Path::new("p"), &known(), &visits, None, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "main.rs:42");
        assert_eq!(hits[0].detail, "function parse · src");
        assert_eq!(
            hits[0].target,
            Target::File {
                path: absolute(Path::new("p"), "src/main.rs"),
                jump: Some(Jump {
                    line: 41,
                    column: 0
                }),
            }
        );
    }

    #[test]
    fn a_place_with_nothing_to_say_has_the_folder_or_nothing() {
        let at = |path: &str| {
            let visits = [visit(path, Some(0), "", 1.0)];
            recent_hits(Path::new("p"), &known(), &visits, None, 1).remove(0)
        };
        assert_eq!(at("src/lib.rs").detail, "src");
        assert_eq!(at("README.md").detail, "");
    }

    #[test]
    fn a_query_that_goes_on_only_looks_at_the_files_that_matched() {
        let paths: Vec<Arc<str>> = (0..400)
            .map(|at| Arc::from(format!("src/part{}/file{at}.rs", at % 20)))
            .collect();
        let search = Mutex::new(PathSearch::new());
        let (_, wide) = rank(&search, "fi", &paths, &[], Path::new("p"));
        assert_eq!(wide, 400);
        let (hits, narrow) = rank(&search, "file12", &paths, &[], Path::new("p"));
        let scanned = search.lock().expect("unpoisoned").scanned();
        assert_eq!(scanned, wide);
        assert!(narrow < wide);
        // The answer is what a search from scratch gives.
        let fresh = Mutex::new(PathSearch::new());
        let (again, total) = rank(&fresh, "file12", &paths, &[], Path::new("p"));
        assert_eq!(total, narrow);
        let names = |hits: &[Hit]| {
            hits.iter()
                .map(|hit| hit.label.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&hits), names(&again));
        // And typing on narrows again from there.
        let _ = rank(&search, "file120", &paths, &[], Path::new("p"));
        assert_eq!(search.lock().expect("unpoisoned").scanned(), narrow);
    }
}
