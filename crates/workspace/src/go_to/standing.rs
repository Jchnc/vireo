//! What puts a file ahead of others that match a query as well: how much it
//! was visited and whether it is open.

use std::collections::HashMap;
use std::sync::Arc;

use vireo_search::Boost;

use super::frecency::Ranked;

/// Boost per point of frecency: a file visited once just now.
const VISIT_UNIT: f64 = 40.0;

/// The most frecency adds to a score.
const VISIT_CAP: u32 = 160;

/// Added for a file that is open in a tab.
const OPEN: u32 = 50;

/// Added for a file that is shown in some editor group.
const VISIBLE: u32 = 80;

/// A file that is open, by path relative to the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenFile {
    pub path: String,
    /// Whether it is the active tab of its group.
    pub visible: bool,
}

/// The index of `path` in the sorted `paths`.
fn index_of(paths: &[Arc<str>], path: &str) -> Option<u32> {
    let at = paths
        .binary_search_by(|known| known.as_ref().cmp(path))
        .ok()?;
    u32::try_from(at).ok()
}

/// What each file adds to its score for a query, by index, ascending: its
/// frecency, up to a cap, and a bonus for being open or in view. `paths` must
/// be sorted; files that are not among them are ignored.
pub(crate) fn boosts(paths: &[Arc<str>], visits: &[Ranked], open: &[OpenFile]) -> Vec<Boost> {
    let mut total: HashMap<u32, u32> = HashMap::new();
    let mut visited: HashMap<u32, f64> = HashMap::new();
    for visit in visits {
        if let Some(at) = index_of(paths, &visit.path) {
            *visited.entry(at).or_default() += visit.score;
        }
    }
    for (at, score) in visited {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "capped and never negative"
        )]
        let boost = ((score * VISIT_UNIT).round() as u32).min(VISIT_CAP);
        *total.entry(at).or_default() += boost;
    }
    for file in open {
        if let Some(at) = index_of(paths, &file.path) {
            *total.entry(at).or_default() += if file.visible { VISIBLE } else { OPEN };
        }
    }
    let mut boosts: Vec<Boost> = total.into_iter().filter(|&(_, boost)| boost > 0).collect();
    boosts.sort_unstable();
    boosts
}

/// The indices of the visited files that still exist, best first.
pub(crate) fn recent_files(paths: &[Arc<str>], visits: &[Ranked]) -> Vec<usize> {
    let mut scores: HashMap<usize, f64> = HashMap::new();
    for visit in visits {
        if let Some(at) = index_of(paths, &visit.path) {
            *scores.entry(at as usize).or_default() += visit.score;
        }
    }
    let mut files: Vec<(usize, f64)> = scores.into_iter().collect();
    files.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    files.into_iter().map(|(at, _)| at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> Vec<Arc<str>> {
        ["a.rs", "b.rs", "src/c.rs", "src/d.rs"]
            .iter()
            .map(|path| Arc::from(*path))
            .collect()
    }

    fn visit(path: &str, score: f64) -> Ranked {
        Ranked {
            path: path.to_owned(),
            line: None,
            label: String::new(),
            score,
        }
    }

    fn open(path: &str, visible: bool) -> OpenFile {
        OpenFile {
            path: path.to_owned(),
            visible,
        }
    }

    #[test]
    fn frecency_becomes_a_capped_boost_by_index() {
        let visits = [visit("src/c.rs", 1.0), visit("a.rs", 9.0)];
        assert_eq!(boosts(&paths(), &visits, &[]), [(0, VISIT_CAP), (2, 40)]);
    }

    #[test]
    fn open_files_and_files_in_view_add_to_it() {
        let visits = [visit("b.rs", 1.0)];
        let open = [open("b.rs", false), open("src/d.rs", true)];
        assert_eq!(
            boosts(&paths(), &visits, &open),
            [(1, 40 + OPEN), (3, VISIBLE)]
        );
    }

    #[test]
    fn files_that_are_gone_are_ignored() {
        let visits = [visit("deleted.rs", 5.0)];
        assert_eq!(
            boosts(&paths(), &visits, &[open("moved.rs", true)]).len(),
            0
        );
        assert_eq!(recent_files(&paths(), &visits).len(), 0);
    }

    #[test]
    fn places_count_for_their_file() {
        let mut place = visit("b.rs", 1.0);
        place.line = Some(12);
        let visits = [visit("b.rs", 1.0), place];
        assert_eq!(boosts(&paths(), &visits, &[]), [(1, 80)]);
        assert_eq!(recent_files(&paths(), &visits), [1]);
    }

    #[test]
    fn recent_files_come_best_first_without_repeats() {
        let visits = [
            visit("src/d.rs", 3.0),
            visit("a.rs", 2.0),
            visit("src/d.rs", 0.5),
            visit("b.rs", 2.0),
        ];
        assert_eq!(recent_files(&paths(), &visits), [3, 0, 1]);
    }
}
