//! Staging the changes of a hunk from the gutter: the lines go to the index, nothing else does.

use std::ops::Range;
use std::path::Path;

use vireo_editor_view::EditorView;
use vireo_git::{GitError, Repository};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{AppContext as _, Context, Entity, Window};

use super::Workspace;

/// How a request to stage ended.
enum Outcome {
    /// At least one hunk went to the index.
    Staged,
    /// Everything asked for was staged already.
    Unchanged,
    Failed(GitError),
}

impl Workspace {
    /// Stages the changes in `rows` of `editor`'s text, as of buffer `version`, and reads the
    /// repository's state again. Does nothing when the text changed since the request.
    pub(super) fn stage_hunks(
        &mut self,
        editor: &Entity<EditorView>,
        version: u64,
        rows: Vec<Range<u32>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        let Some(path) = view.path().map(Path::to_path_buf) else {
            return;
        };
        let buffer = view.editor().buffer();
        if buffer.version() != version
            || self.git_root().is_none()
            || self.remote_fs(&path).is_some()
        {
            return;
        }
        let rope = buffer.rope().clone();
        cx.spawn_in(window, async move |this, cx| {
            let outcome = cx
                .background_spawn(async move { stage(&path, &rope.to_string(), &rows) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                match outcome {
                    Outcome::Staged => {}
                    Outcome::Unchanged => window.push_notification(
                        Notification::info("That change is already staged."),
                        cx,
                    ),
                    Outcome::Failed(err) => window.push_notification(
                        Notification::error(err.detail()).title("The change could not be staged"),
                        cx,
                    ),
                }
                this.refresh_git(cx);
            });
        })
        .detach();
    }
}

/// Stages each of `rows` of `text`, the text of `path`.
fn stage(path: &Path, text: &str, rows: &[Range<u32>]) -> Outcome {
    let repo = match Repository::discover(path.parent().unwrap_or(path)) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Outcome::Failed(GitError::OutsideRepository(path.to_path_buf())),
        Err(err) => return Outcome::Failed(err),
    };
    let mut any = false;
    for hunk in rows {
        match repo.stage_hunk(path, text, hunk) {
            Ok(staged) => any |= staged,
            Err(err) => return Outcome::Failed(err),
        }
    }
    if any {
        Outcome::Staged
    } else {
        Outcome::Unchanged
    }
}
