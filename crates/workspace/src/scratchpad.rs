//! The scratchpad: a developer's own notes, todo lists, drawings and ideas.
//!
//! What is kept, where, and how it is searched is in `vireo-scratchpad`. Here are its views:
//! the list in the sidebar, the todo list and the canvas in tabs, and what they share, the
//! [`Library`] of what the files hold. Notes and ideas are Markdown files, so they open in
//! ordinary editors and have everything an editor has.
//!
//! Todos, notes and ideas can point at places in the files of the folders that are open. How a
//! reference finds its file again is in `refs`, what is known of the files in the
//! [`RefTracker`], and a reference is drawn as a [`chip`].

mod canvas;
mod chip;
mod draw_view;
mod library;
mod panel;
mod refs;
mod todo_view;
mod tracker;

use std::ops::Range;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::{App, WeakEntity};

pub(crate) use self::chip::{HEIGHT as CHIP_HEIGHT, chip};
pub(crate) use self::draw_view::{DrawEvent, DrawView};
pub(crate) use self::library::{Library, global_dir};
pub(crate) use self::panel::{ScratchEvent, ScratchpadPanel, kind_icon, tools};
pub(crate) use self::refs::{Folders, OpenRoot, Resolved, asks_for_file, capture, line_of, locate};
pub(crate) use self::todo_view::{Pick, TodoEvent, TodoView};
pub(crate) use self::tracker::RefTracker;

/// Who a file chosen for a reference is for.
#[derive(Clone)]
pub(crate) enum RefTarget {
    /// A todo of a list, or the one being typed.
    Todo {
        view: WeakEntity<TodoView>,
        pick: Pick,
    },
    /// A place in a note or an idea, as the Markdown link that takes the place of `replace`,
    /// which holds `expect` until then: the `@` that asked for the file, the reference that is
    /// being changed, or nothing where the cursor is.
    Note {
        editor: WeakEntity<EditorView>,
        replace: Range<usize>,
        expect: String,
    },
}

/// Registers the keys of the scratchpad's views. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    panel::init(cx);
    draw_view::init(cx);
}
