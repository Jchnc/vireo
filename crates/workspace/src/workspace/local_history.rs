//! Keeping a copy of a file before something replaces its text.

use std::path::Path;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{App, Entity};

use super::Workspace;
use crate::local_history::{self, Limits, Reason, Taken};
use crate::settings;

impl Workspace {
    /// The limits of the copies kept of the file at `path`, or `None` when
    /// history is turned off or the file is on a remote host, whose saves
    /// run over the network and do not go through here.
    pub(super) fn history_limits(&self, path: &Path, cx: &App) -> Option<Limits> {
        if self.remote_fs(path).is_some() || Self::is_remote_file(path) {
            return None;
        }
        local_history::limits(&settings::local_history_settings(cx))
    }

    /// Keeps the file of `editor` as it is on disk, which a save is about to
    /// replace.
    pub(super) fn keep_before_save(&self, editor: &Entity<EditorView>, cx: &App) {
        let Some(path) = editor.read(cx).path() else {
            return;
        };
        if let Some(limits) = self.history_limits(path, cx) {
            local_history::keep_file(path, Reason::Saved, limits);
        }
    }

    /// Takes the text of `editor` as it is now, for a copy to keep when a
    /// change from outside the editor replaces it. `None` when history does
    /// not apply to the file or it is too big.
    pub(super) fn take_text(&self, editor: &Entity<EditorView>, cx: &App) -> Option<Taken> {
        let view = editor.read(cx);
        let path = view.path()?;
        let limits = self.history_limits(path, cx)?;
        let editor = view.editor();
        let len = u64::try_from(editor.buffer().len()).unwrap_or(u64::MAX);
        local_history::fits(len, &limits)
            .then(|| Taken::new(path.to_path_buf(), editor.encoder(), limits))
    }
}
