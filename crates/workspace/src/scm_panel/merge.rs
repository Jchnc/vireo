//! The Merge Changes section of the Source Control panel: files with conflicts, how many
//! conflicts each still holds, and when it can be marked as resolved.
//!
//! The count is read from the saved file, since that is what staging takes. It is zero for a file
//! git calls conflicted without markers in it (one side deleted it), which is the user's to stage
//! as they decide.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_core::conflicts::{find_in_text, has_start_marker};
use vireo_git::Change;
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _};
use vireo_ui::gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div};

use super::{ScmEvent, ScmPanel, row_button};
use vireo_ui::zoom::zoomed;

/// Files longer than this, in bytes, are not read for conflicts, as in the editor.
const MAX_READ_BYTES: u64 = 8 * 1024 * 1024;

impl ScmPanel {
    /// The conflicts a conflicted file still holds, as of the last read; none until it is read.
    fn conflicts_left(&self, change: &Change) -> usize {
        self.markers.get(&change.path).copied().unwrap_or(0)
    }

    /// The button of the Merge Changes header: marks the files with nothing left as resolved.
    pub(super) fn merge_header_actions(&self, cx: &mut Context<Self>) -> Vec<IconButton> {
        let ready = resolved(&self.changes.conflicted, &self.markers);
        let tip = match ready.len() {
            0 => "No file is ready to be marked as resolved".to_owned(),
            1 => "Mark the Resolved File as Resolved".to_owned(),
            n => format!("Mark the {n} Resolved Files as Resolved"),
        };
        vec![
            IconButton::new("mark-resolved-all", IconName::Check)
                .row()
                .tooltip(tip)
                .disabled(ready.is_empty())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.stage(ready.clone(), window, cx);
                })),
        ]
    }

    /// The buttons of a conflicted file: open it, and mark it as resolved once the saved file has
    /// no conflict left, which the tip says until then.
    pub(super) fn merge_file_actions(
        &self,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> Vec<IconButton> {
        let left = self.conflicts_left(change);
        let path = change.path.clone();
        let open = change.path.clone();
        let tip = if left == 0 {
            "Mark as Resolved".to_owned()
        } else {
            left_text(left)
        };
        vec![
            row_button("open-conflicted", IconName::FileText, "Open File").on_click(
                cx.listener(move |_, _, _, cx| cx.emit(ScmEvent::OpenFile(open.clone()))),
            ),
            IconButton::new("mark-resolved", IconName::Check)
                .row()
                .tooltip(tip)
                .disabled(left > 0)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.stage(vec![path.clone()], window, cx);
                })),
        ]
    }

    /// What ends the row of a conflicted file: the conflicts it still holds, or a check mark.
    pub(super) fn merge_trailing(&self, change: &Change, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        match self.conflicts_left(change) {
            0 => Icon::new(IconName::Check)
                .with_size(zoomed(13.0))
                .text_color(theme.success)
                .into_any_element(),
            left => div()
                .text_size(zoomed(11.0))
                .text_color(theme.warning)
                .child(left.to_string())
                .into_any_element(),
        }
    }
}

/// The conflicts still in each of `files`, by path.
pub(super) fn count_all(files: &[Change]) -> HashMap<PathBuf, usize> {
    files
        .iter()
        .map(|change| (change.path.clone(), count_conflicts(&change.path)))
        .collect()
}

/// The conflicts left in the saved file at `path`: none when it cannot be read.
fn count_conflicts(path: &Path) -> usize {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0;
    };
    if meta.len() > MAX_READ_BYTES {
        return 0;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return 0;
    };
    let text = String::from_utf8_lossy(&bytes);
    if has_start_marker(&text) {
        find_in_text(&text).len()
    } else {
        0
    }
}

/// What says why a file cannot be marked as resolved yet.
pub(super) fn left_text(count: usize) -> String {
    match count {
        1 => "1 conflict left in the saved file".to_owned(),
        n => format!("{n} conflicts left in the saved file"),
    }
}

/// The files of `files` with no conflict left, which can be marked as resolved.
pub(super) fn resolved(files: &[Change], counts: &HashMap<PathBuf, usize>) -> Vec<PathBuf> {
    files
        .iter()
        .filter(|change| counts.get(&change.path).copied().unwrap_or(0) == 0)
        .map(|change| change.path.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use vireo_git::FileChange;

    use super::*;

    fn change(path: &Path) -> Change {
        Change {
            path: path.to_path_buf(),
            kind: FileChange::Modified,
        }
    }

    const CONFLICT: &str = "a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> topic\nb\n";

    #[test]
    fn a_file_counts_its_conflicts() {
        let dir = tempfile::tempdir().expect("temp dir");
        let two = dir.path().join("two.txt");
        std::fs::write(&two, format!("{CONFLICT}{CONFLICT}")).expect("write");
        let crlf = dir.path().join("crlf.txt");
        std::fs::write(&crlf, CONFLICT.replace('\n', "\r\n")).expect("write");
        assert_eq!(count_conflicts(&two), 2);
        assert_eq!(count_conflicts(&crlf), 1);
    }

    #[test]
    fn a_file_without_conflicts_or_that_cannot_be_read_counts_none() {
        let dir = tempfile::tempdir().expect("temp dir");
        let clean = dir.path().join("clean.txt");
        std::fs::write(&clean, "a\nb\n").expect("write");
        let binary = dir.path().join("binary.bin");
        std::fs::write(&binary, [0xff, 0xfe, 0x00, 0x01]).expect("write");
        assert_eq!(count_conflicts(&clean), 0);
        assert_eq!(count_conflicts(&binary), 0);
        assert_eq!(count_conflicts(&dir.path().join("deleted.txt")), 0);
        assert_eq!(count_conflicts(dir.path()), 0);
    }

    #[test]
    fn markers_in_strings_do_not_block_marking_a_file_resolved() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("code.rs");
        std::fs::write(&path, "let s = \"<<<<<<< HEAD\";\n").expect("write");
        assert_eq!(count_conflicts(&path), 0);
    }

    #[test]
    fn only_files_with_nothing_left_can_be_marked_resolved() {
        let files: Vec<Change> = ["a", "b", "c"]
            .iter()
            .map(|name| change(Path::new(name)))
            .collect();
        let counts = HashMap::from([
            (PathBuf::from("a"), 0),
            (PathBuf::from("b"), 2),
            // Not counted yet: nothing is known against it.
        ]);
        assert_eq!(
            resolved(&files, &counts),
            [PathBuf::from("a"), PathBuf::from("c")]
        );
    }

    #[test]
    fn the_reason_counts_the_conflicts() {
        assert_eq!(left_text(1), "1 conflict left in the saved file");
        assert_eq!(left_text(3), "3 conflicts left in the saved file");
    }
}
