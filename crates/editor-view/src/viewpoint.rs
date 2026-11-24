//! Looking at a line without going there: the view scrolls to it and tints
//! it, while the cursors stay where they are, and can be put back as they
//! were.

use vireo_editor_core::Selections;
use vireo_ui::gpui::Context;

use crate::geometry::{centred, count_f32};
use crate::view::EditorView;

/// Where an editor was looking: how far it was scrolled and what was
/// selected.
#[derive(Debug, Clone, PartialEq)]
pub struct Viewpoint {
    top: f32,
    left: f32,
    selections: Selections,
}

impl Viewpoint {
    /// The selections to put back over `current`, as `(anchor, head)` offsets
    /// with the index of the newest, or `None` when they are the same.
    fn selections_to_restore(&self, current: &Selections) -> Option<(Vec<(usize, usize)>, usize)> {
        (self.selections != *current).then(|| {
            let ranges = self
                .selections
                .iter()
                .map(|selection| (selection.anchor, selection.head))
                .collect();
            (ranges, self.selections.newest_index())
        })
    }
}

impl EditorView {
    /// Where the view is looking now, to come back to with
    /// [`EditorView::return_to`].
    pub fn viewpoint(&self) -> Viewpoint {
        Viewpoint {
            top: self.scroll_top,
            left: self.scroll_left,
            selections: self.editor.selections().clone(),
        }
    }

    /// Scrolls `line` (0-based, clamped to the text) to the middle of the
    /// view and tints it. The cursors do not move. Nothing happens before
    /// the first frame has given the view its size.
    pub fn peek_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(layout) = self.layout else {
            return;
        };
        let line = line.min(self.editor.buffer().line_count().saturating_sub(1));
        let first = count_f32(self.rows.start_of(line));
        let last = first + count_f32(self.rows.rows_of(line).max(1));
        let top = centred(
            layout.height(),
            first * layout.line_height,
            last * layout.line_height,
        );
        self.peeked = Some(line);
        self.set_scroll(top, self.scroll_left);
        // Asked for, so not announced back.
        self.reported_scroll = self.scroll_top;
        cx.notify();
    }

    /// Stops tinting the line [`EditorView::peek_line`] showed and leaves
    /// the view where it is.
    pub fn end_peek(&mut self, cx: &mut Context<Self>) {
        if self.peeked.take().is_some() {
            cx.notify();
        }
    }

    /// Puts the view back as `viewpoint` had it: the same scroll and the
    /// same selections. Ends any peek.
    pub fn return_to(&mut self, viewpoint: &Viewpoint, cx: &mut Context<Self>) {
        self.peeked = None;
        if let Some((ranges, newest)) = viewpoint.selections_to_restore(self.editor.selections()) {
            self.editor.restore_selections(&ranges, newest);
        }
        self.set_scroll(viewpoint.top, viewpoint.left);
        self.reported_scroll = self.scroll_top;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Selection;

    use super::*;

    fn viewpoint(selections: Selections) -> Viewpoint {
        Viewpoint {
            top: 120.0,
            left: 0.0,
            selections,
        }
    }

    #[test]
    fn selections_that_did_not_change_are_left_alone() {
        let selections = Selections::single(Selection::new(3, 9));
        assert_eq!(
            viewpoint(selections.clone()).selections_to_restore(&selections),
            None
        );
    }

    #[test]
    fn selections_that_moved_are_put_back_with_the_newest_marked() {
        let mut before = Selections::single(Selection::new(3, 9));
        before.add(Selection::cursor(20));
        let after = Selections::single(Selection::cursor(50));
        let (ranges, newest) = viewpoint(before)
            .selections_to_restore(&after)
            .expect("a change");
        assert_eq!(ranges, [(3, 9), (20, 20)]);
        assert_eq!(newest, 1);
    }
}
