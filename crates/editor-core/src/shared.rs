//! The text of one document, held once and shared by every editor that
//! shows it.
//!
//! The buffer, with its undo history and saved state, lives here; each
//! editor over it keeps its own selections. Editors run on one thread, so
//! the cell is a plain `RefCell`: borrows are short and never overlap.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ropey::Rope;

use crate::buffer::Buffer;
use crate::selection::Selections;

/// Names an editor among those sharing a buffer.
pub(crate) type EditorId = u64;

/// A fresh name; none repeats during a run.
pub(crate) fn next_editor_id() -> EditorId {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What the editors of a document have in common.
#[derive(Debug)]
pub(crate) struct Document {
    pub(crate) buffer: Buffer,
    /// The selections from before each undo step, indexed by step, with the
    /// editor they belong to: undo puts the cursors back where they were,
    /// but only for the editor that made the step.
    pub(crate) undo_selections: Vec<(EditorId, Selections)>,
}

/// A handle on a [`Document`]; cloning it shares the document.
#[derive(Debug, Clone)]
pub(crate) struct Shared(Rc<RefCell<Document>>);

impl Shared {
    pub(crate) fn new(buffer: Buffer) -> Self {
        Self(Rc::new(RefCell::new(Document {
            buffer,
            undo_selections: Vec::new(),
        })))
    }

    pub(crate) fn buffer(&self) -> Ref<'_, Buffer> {
        Ref::map(self.0.borrow(), |document| &document.buffer)
    }

    pub(crate) fn buffer_mut(&self) -> RefMut<'_, Buffer> {
        RefMut::map(self.0.borrow_mut(), |document| &mut document.buffer)
    }

    pub(crate) fn rope(&self) -> Ref<'_, Rope> {
        Ref::map(self.buffer(), Buffer::rope)
    }

    pub(crate) fn document(&self) -> Ref<'_, Document> {
        self.0.borrow()
    }

    pub(crate) fn document_mut(&self) -> RefMut<'_, Document> {
        self.0.borrow_mut()
    }

    /// Whether both handles are on the same document.
    #[cfg(test)]
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// How many handles there are on the document.
    #[cfg(test)]
    pub(crate) fn handles(&self) -> usize {
        Rc::strong_count(&self.0)
    }
}
