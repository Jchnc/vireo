//! Picking several rows of the tree at once: which paths a range covers, and
//! which of the picked paths an operation has to be given.

use std::path::{Path, PathBuf};

/// The rows from `from` to `to`, both included and whichever comes first, out
/// of `order`, the paths of the rows from top to bottom. Empty when either
/// is not among them.
pub(super) fn span<'a>(
    order: impl IntoIterator<Item = &'a Path>,
    from: &Path,
    to: &Path,
) -> Vec<PathBuf> {
    let order: Vec<&Path> = order.into_iter().collect();
    let (Some(a), Some(b)) = (
        order.iter().position(|path| *path == from),
        order.iter().position(|path| *path == to),
    ) else {
        return Vec::new();
    };
    order[a.min(b)..=a.max(b)]
        .iter()
        .map(|path| path.to_path_buf())
        .collect()
}

/// `paths` without those that lie inside another of them: a folder picked
/// together with a file in it is the folder alone, which carries the file
/// along. The order is kept.
pub(super) fn outermost(paths: &[PathBuf]) -> Vec<PathBuf> {
    paths
        .iter()
        .filter(|path| {
            !paths
                .iter()
                .any(|other| other != *path && path.starts_with(other))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_range_runs_in_either_direction() {
        let rows = paths(&["p/a", "p/b", "p/b/c", "p/d"]);
        let order = || rows.iter().map(PathBuf::as_path);
        assert_eq!(
            span(order(), Path::new("p/a"), Path::new("p/b/c")),
            paths(&["p/a", "p/b", "p/b/c"])
        );
        assert_eq!(
            span(order(), Path::new("p/d"), Path::new("p/b")),
            paths(&["p/b", "p/b/c", "p/d"])
        );
        assert_eq!(
            span(order(), Path::new("p/b"), Path::new("p/b")),
            paths(&["p/b"])
        );
    }

    #[test]
    fn a_range_with_an_unknown_end_is_empty() {
        let rows = paths(&["p/a", "p/b"]);
        let order = || rows.iter().map(PathBuf::as_path);
        assert_eq!(
            span(order(), Path::new("p/a"), Path::new("p/gone")),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            span(order(), Path::new("p/gone"), Path::new("p/b")),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_folder_stands_for_what_is_picked_inside_it() {
        let picked = paths(&["p/src/main.rs", "p/src", "p/README.md", "p/src/ui/a.rs"]);
        assert_eq!(outermost(&picked), paths(&["p/src", "p/README.md"]));
    }

    #[test]
    fn a_name_that_merely_starts_alike_is_not_inside() {
        let picked = paths(&["p/src", "p/src2/a.rs"]);
        assert_eq!(outermost(&picked), picked);
    }
}
