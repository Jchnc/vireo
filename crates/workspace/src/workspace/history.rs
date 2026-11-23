//! A file's history: the commits that touched it, and each one's change shown as a comparison.

use std::path::{Path, PathBuf};

use vireo_git::{FileCommit, GitError, Repository};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::{Workspace, file_name};
use crate::actions::ViewFileHistory;
use crate::quick_input::{QuickColumn, QuickInputOptions, QuickItem};

/// Commits listed for a file; older ones are rarely wanted, and the list filters as you type.
const HISTORY_LIMIT: usize = 300;

impl Workspace {
    /// Lists the commits of the active file.
    pub(super) fn view_file_history(
        &mut self,
        _: &ViewFileHistory,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = self
            .active_editor()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf));
        match path {
            Some(path) => self.show_file_history(path, window, cx),
            None => window.push_notification(
                Notification::info("Save the file, and commit it, to see its history."),
                cx,
            ),
        }
    }

    /// Lists the commits that changed `path` in the quick input; choosing one opens what it
    /// changed.
    pub(crate) fn show_file_history(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.remote_fs(&path).is_some() || Self::is_remote_file(&path) {
            window.push_notification(
                Notification::info("File history is not available for remote folders."),
                cx,
            );
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let target = path.clone();
            let read = cx
                .background_spawn(async move { history_of(&target) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(commits) if commits.is_empty() => window.push_notification(
                    Notification::info(format!("{} has no commits yet.", file_name(Some(&path)))),
                    cx,
                ),
                Ok(commits) => this.show_history_picker(path, commits, window, cx),
                Err(err) => window.push_notification(
                    Notification::error(err.detail()).title("The history could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn show_history_picker(
        &mut self,
        path: PathBuf,
        commits: Vec<FileCommit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: Some(format!("History of {}", file_name(Some(&path))).into()),
            placeholder: "Select a commit to see what it changed in the file".into(),
            items: commits.iter().map(commit_item).collect(),
            empty_text: Some("No matching commits".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some(commit) = item.and_then(|index| commits.get(index)) {
                this.open_commit_diff(&path, commit, window, cx);
            }
        });
    }
}

/// The commits of `path`, found through the repository its folder belongs to.
fn history_of(path: &Path) -> Result<Vec<FileCommit>, GitError> {
    let folder = path.parent().unwrap_or(path);
    let repo = Repository::discover(folder)?
        .ok_or_else(|| GitError::OutsideRepository(path.to_path_buf()))?;
    repo.file_history(path, HISTORY_LIMIT)
}

/// Subjects at least this long, in characters, are likely cut off in a row, so
/// they carry the whole subject as a tooltip.
const TIP_MIN_CHARS: usize = 44;

/// Width of the cell of the commit's short id, which is monospace.
const ID_WIDTH: f32 = 56.0;

/// Width of the cell of the author's name.
const AUTHOR_WIDTH: f32 = 104.0;

/// Width of the cell of the commit's age, as in `11 months ago`.
const DATE_WIDTH: f32 = 82.0;

/// A picker row: the subject, which gives way when it is long, then cells
/// for the commit's id, author and age that line up from row to row.
fn commit_item(commit: &FileCommit) -> QuickItem {
    let subject = &commit.subject;
    QuickItem {
        label: subject.clone().into(),
        columns: vec![
            QuickColumn::new(commit.short_id.clone(), ID_WIDTH).mono(),
            QuickColumn::new(commit.author.clone(), AUTHOR_WIDTH),
            QuickColumn::new(commit.date.clone(), DATE_WIDTH).end(),
        ],
        tooltip: (subject.chars().count() >= TIP_MIN_CHARS).then(|| subject.clone().into()),
        ..QuickItem::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(subject: &str) -> FileCommit {
        FileCommit {
            id: "3e1f6a0c9d8b".into(),
            short_id: "3e1f6a0".into(),
            author: "Ada Lovelace".into(),
            date: "2 hours ago".into(),
            subject: subject.into(),
            path: "a.txt".into(),
            previous_path: "a.txt".into(),
        }
    }

    #[test]
    fn rows_show_the_subject_then_cells_for_id_author_and_age() {
        let item = commit_item(&commit("Tidy the greeting"));
        assert_eq!(item.label, "Tidy the greeting");
        assert!(item.detail.is_empty());
        let texts: Vec<&str> = item.columns.iter().map(|c| c.text.as_ref()).collect();
        assert_eq!(texts, ["3e1f6a0", "Ada Lovelace", "2 hours ago"]);
        // The cells have the same widths in every row, so they line up.
        let again = commit_item(&commit("Another change entirely"));
        let widths = |item: &QuickItem| item.columns.iter().map(|c| c.width).collect::<Vec<_>>();
        assert_eq!(widths(&item), widths(&again));
        assert!(item.columns[0].mono && item.columns[2].end);
    }

    #[test]
    fn only_a_long_subject_carries_a_tooltip() {
        assert_eq!(commit_item(&commit("Tidy the greeting")).tooltip, None);
        let long = "Harden sign-in, sessions and email changes, require verified emails";
        let item = commit_item(&commit(long));
        assert_eq!(item.tooltip.as_deref(), Some(long));
    }
}
