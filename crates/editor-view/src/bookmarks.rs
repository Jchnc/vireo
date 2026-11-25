//! Bookmarks in the gutter: a small bookmark beside the lines the person marked,
//! which a click takes away.
//!
//! The view knows only what to draw. Which lines are bookmarked, and what
//! they are called, belongs to the window around it: it answers a click, which
//! arrives as [`EditorEvent::BookmarkRequested`], with
//! [`EditorView::set_bookmarks`]. Marks follow the text as it is edited, and
//! [`EditorView::bookmark_moves`] tells where they went.

use vireo_ui::gpui::{Bounds, Context, Pixels, Point};

use crate::runs::map_line;
use crate::view::{EditorEvent, EditorView};

/// A bookmark on a line, as the gutter draws it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookmarkMark {
    /// The line, from zero.
    pub line: usize,
    /// What the person called it, which its tip says.
    pub label: Option<String>,
}

/// What the view keeps about bookmarks.
#[derive(Default)]
pub(crate) struct BookmarkGutter {
    marks: Vec<BookmarkMark>,
    /// The version of the text the marks' lines are of.
    version: u64,
    /// Where each bookmark was drawn last frame, with its line.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
}

impl EditorView {
    /// Shows the bookmarks in `marks`, by line, replacing those shown.
    pub fn set_bookmarks(&mut self, marks: Vec<BookmarkMark>, cx: &mut Context<Self>) {
        let version = self.editor.buffer().version();
        self.tell_peers(cx, {
            let marks = marks.clone();
            move |peer, cx| {
                peer.bookmarks.marks.clone_from(&marks);
                peer.bookmarks.version = version;
                cx.notify();
            }
        });
        self.bookmarks.marks = marks;
        self.bookmarks.version = version;
        cx.notify();
    }

    /// Where the lines of the bookmarks shown went as the text was edited
    /// since: each line as it was given, and as it is now, or `None` when an
    /// edit rewrote it.
    pub fn bookmark_moves(&self) -> Vec<(usize, Option<usize>)> {
        let changes = self.changes_since_bookmarks();
        self.bookmarks
            .marks
            .iter()
            .map(|mark| (mark.line, map_line(mark.line, &changes)))
            .collect()
    }

    /// Whether any bookmark is shown, which the window asks before it looks
    /// where they went.
    pub fn has_bookmarks(&self) -> bool {
        !self.bookmarks.marks.is_empty()
    }

    /// The bookmarks shown, on the lines they are on now.
    pub(crate) fn current_bookmarks(&self) -> Vec<BookmarkMark> {
        let changes = self.changes_since_bookmarks();
        self.bookmarks
            .marks
            .iter()
            .filter_map(|mark| {
                let line = map_line(mark.line, &changes)?;
                Some(BookmarkMark {
                    line,
                    ..mark.clone()
                })
            })
            .collect()
    }

    /// The edits since the bookmarks were given, or none when they are not
    /// known any more.
    fn changes_since_bookmarks(&self) -> Vec<vireo_editor_core::TextChange> {
        self.editor
            .buffer()
            .changes_since(self.bookmarks.version)
            .unwrap_or_default()
    }

    /// The line of the bookmark drawn at `position`.
    pub(crate) fn bookmark_hit(&self, position: Point<Pixels>) -> Option<usize> {
        self.bookmarks
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, line)| *line)
    }

    /// Asks the window to take away the bookmark on `line`.
    pub(crate) fn request_bookmark_removal(&mut self, line: usize, cx: &mut Context<Self>) {
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::BookmarkRequested { line });
    }
}
