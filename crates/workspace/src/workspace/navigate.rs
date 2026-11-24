//! Going to a place the go-to picker or a command names: a file, and a line
//! in it.

use std::path::Path;

use vireo_editor_core::Point;
use vireo_editor_view::EditorView;
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use crate::go_to::query::Jump;

impl Workspace {
    /// Puts the cursor of `editor` at `jump`, clamped to the text.
    pub(super) fn jump_in(
        editor: &Entity<EditorView>,
        jump: Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let row = jump.line.min(buffer.line_count().saturating_sub(1));
            let line = buffer.line(row).to_string();
            // Columns count characters, as shown in the status bar.
            let column = line
                .char_indices()
                .nth(jump.column)
                .map_or(line.trim_end_matches('\n').len(), |(byte, _)| byte);
            let offset = buffer.point_to_offset(Point { row, column });
            view.select_range(offset..offset, window, cx);
        });
    }

    /// Opens the file at `path`, at `jump` when there is one.
    pub(super) fn open_jump(
        &mut self,
        path: &Path,
        jump: Option<Jump>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path.to_path_buf(), window, cx);
        let Some(jump) = jump else {
            return;
        };
        // A file that could not be opened leaves the one before it active.
        if let Some(editor) = self
            .active_editor()
            .filter(|editor| editor.read(cx).path() == Some(path))
            .cloned()
        {
            Self::jump_in(&editor, jump, window, cx);
        }
    }
}
