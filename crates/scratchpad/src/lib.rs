//! The scratchpad: a developer's own space for notes, todo lists, drawings and ideas.
//!
//! Everything is a plain file. Notes and ideas are Markdown, todo lists and drawings are JSON,
//! and each belongs to a scope: the user's, kept under the configuration folder, or a project's,
//! kept in the project's `.vireo/scratchpad` folder, which can be committed or ignored as the
//! project likes. A scope's folder holds one folder for each kind of item and an `index.json`
//! with what the items do not hold themselves, which is whether they are pinned and their tags.
//!
//! Nothing here depends on a window or a thread. A [`Store`] reads and writes the files,
//! [`TodoList`] and [`Board`] are the models of the two JSON kinds, [`search`] ranks what a
//! query finds, and [`export_png`] draws a drawing into an image. A drawing keeps its pictures
//! as files beside it, in an [`ImageStore`]. A [`FileRef`] is a place in a file that a todo,
//! a note or an idea points at, and a [`RenameLog`] is how it follows the file when Vireo
//! renames it. The workspace owns the views, the debouncing of saves and the threads they run
//! on.
//!
//! Files are replaced atomically and are never deleted: an item that is removed is moved to the
//! scope's `.trash` folder, and a file that cannot be read is renamed aside rather than
//! overwritten, so a crash or a bad edit never loses what was kept.

#![warn(missing_docs)]

mod drawing;
mod export;
mod images;
mod index;
mod item;
mod mention;
mod reference;
mod renames;
mod search;
mod store;
mod todo;

pub use drawing::{
    Board, Element, Ink, MAX_ZOOM, MIN_IMAGE_SIDE, MIN_ZOOM, Pt, STROKE_WIDTH, Saved, Shape,
    TEXT_SIZE, Tool, View, arrow_head, bounds_of_ids, finish_stroke, first_size, grip_at, in_box,
    pick, resized_box, simplify, text_extent,
};
pub use export::{Exported, Palette, export_png};
pub use images::{Added, DISPLAY_SIDE, Decoded, ImageStore, MAX_BYTES, decode, is_image};
pub use index::{Index, Meta};
pub use item::{ItemRef, Kind, Scope, is_note_path, slug};
pub use mention::{Mention, find_mentions, mention_at, spell};
pub use reference::{
    FileRef, Found, Piece, SCHEME, find_links, join, link_mentions, mentions_of, pieces,
    plain_text, relative_path,
};
pub use renames::{RenameLog, slashed};
pub use search::{Doc, Hit, search};
pub use store::{Entry, INBOX, Loaded, Store};
pub use todo::{Todo, TodoList};
