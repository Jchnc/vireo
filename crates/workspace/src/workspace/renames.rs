//! Following a file that another program renamed.
//!
//! Renaming in the explorer moves the tabs of the file along with it. Another program, `git mv`
//! among them, only tells that a file went away and another appeared; a tab that stayed on the
//! file that is gone would be left showing nothing that exists. So the tab of a file that went
//! away moves to the file that appeared with the very text the tab holds.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use vireo_project::{ChangeKind, PathChange};
use vireo_ui::gpui::{Context, Window};

use super::Workspace;

/// Where the file at `path` may have gone, given the paths a batch of changes removed and
/// created: the created paths when `path` itself was removed, and the same place inside a created
/// folder when a folder that holds it was removed.
fn moved_candidates(path: &Path, removed: &[&Path], created: &[&Path]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for from in removed.iter().filter(|from| path.starts_with(from)) {
        let Ok(rest) = path.strip_prefix(from) else {
            continue;
        };
        for to in created {
            let candidate = if rest.as_os_str().is_empty() {
                (*to).to_path_buf()
            } else {
                to.join(rest)
            };
            if candidate != path && !found.contains(&candidate) {
                found.push(candidate);
            }
        }
    }
    found
}

impl Workspace {
    /// Moves the tabs of files that other programs renamed, as far as the changes in `changes`
    /// and the text of the tabs tell. A tab with unsaved edits stays, as the text it holds no
    /// longer says which file it was; so does one that more than one new file could be.
    pub(super) fn follow_external_renames(
        &mut self,
        changes: &[PathChange],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let paths = |kind| {
            changes
                .iter()
                .filter(|change| change.kind == kind)
                .map(|change| change.path.as_path())
                .collect::<Vec<_>>()
        };
        let (removed, created) = (paths(ChangeKind::Removed), paths(ChangeKind::Created));
        if removed.is_empty() || created.is_empty() {
            return;
        }
        let mut claimed = HashSet::new();
        let mut moves = Vec::new();
        for editor in self.hosts() {
            let view = editor.read(cx);
            let Some(path) = view.path() else {
                continue;
            };
            let text = view.editor().encode();
            if view.editor().is_dirty() || text.is_empty() {
                continue;
            }
            let mut same_text = moved_candidates(path, &removed, &created)
                .into_iter()
                .filter(|candidate| {
                    !claimed.contains(candidate)
                        && std::fs::read(candidate).is_ok_and(|on_disk| on_disk == text)
                });
            if let (Some(to), None) = (same_text.next(), same_text.next()) {
                claimed.insert(to.clone());
                moves.push((path.to_path_buf(), to));
            }
        }
        for (from, to) in moves {
            self.follow_rename(&from, &to, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(path: &str) -> PathBuf {
        PathBuf::from(path)
    }

    #[test]
    fn a_removed_file_may_have_gone_to_any_file_that_appeared() {
        let moved = moved_candidates(
            Path::new("/w/a.txt"),
            &[Path::new("/w/a.txt")],
            &[Path::new("/w/b.txt"), Path::new("/w/sub/a.txt")],
        );
        assert_eq!(moved, [p("/w/b.txt"), p("/w/sub/a.txt")]);
    }

    #[test]
    fn a_file_in_a_removed_folder_may_be_in_the_folder_that_appeared() {
        let moved = moved_candidates(
            Path::new("/w/old/src/lib.rs"),
            &[Path::new("/w/old")],
            &[Path::new("/w/new")],
        );
        assert_eq!(moved, [p("/w/new/src/lib.rs")]);
    }

    #[test]
    fn files_that_were_not_removed_have_no_candidates() {
        let moved = moved_candidates(
            Path::new("/w/keep.txt"),
            &[Path::new("/w/a.txt"), Path::new("/w/old")],
            &[Path::new("/w/b.txt")],
        );
        assert_eq!(moved, Vec::<PathBuf>::new());
        // A removed path that only starts with the same letters is another file.
        let moved = moved_candidates(
            Path::new("/w/old2/x.txt"),
            &[Path::new("/w/old")],
            &[Path::new("/w/new")],
        );
        assert_eq!(moved, Vec::<PathBuf>::new());
    }

    #[test]
    fn a_file_is_never_its_own_candidate() {
        let moved = moved_candidates(
            Path::new("/w/a.txt"),
            &[Path::new("/w/a.txt")],
            &[Path::new("/w/a.txt")],
        );
        assert_eq!(moved, Vec::<PathBuf>::new());
    }
}
