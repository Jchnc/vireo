//! The scratchpad: a developer's own notes, todo lists, drawings and ideas.
//!
//! What is kept, where, and how it is searched is in `vireo-scratchpad`. Here are its views:
//! the list in the sidebar, the todo list and the canvas in tabs, and what they share, the
//! [`Library`] of what the files hold. Notes and ideas are Markdown files, so they open in
//! ordinary editors and have everything an editor has.

mod canvas;
mod draw_view;
mod library;
mod panel;
mod todo_view;

use vireo_ui::gpui::App;

pub(crate) use self::draw_view::{DrawEvent, DrawView};
pub(crate) use self::library::{Library, global_dir};
pub(crate) use self::panel::{ScratchEvent, ScratchpadPanel, kind_icon, tools};
pub(crate) use self::todo_view::{TodoEvent, TodoView};

/// Registers the keys of the scratchpad's views. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    panel::init(cx);
    draw_view::init(cx);
}
