//! What the view does with block rows: takes them from their owners, keeps the text where it
//! is when they come and go, and turns the pointer over them into hover and clicks.

use vireo_ui::gpui::{Bounds, Context, EntityId, Pixels, Point, SharedString, Window};

use crate::blocks::{Block, BlockSide, Owner};
use crate::view::{EditorEvent, EditorView};

/// A piece of a block that can be clicked: the set it is in, its place in the set and what the
/// owner calls the piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub set: usize,
    pub block: usize,
    pub action: usize,
}

/// The pointer and the clickable pieces of block rows.
#[derive(Default)]
pub(crate) struct BlockUi {
    /// The piece the pointer is over.
    pub hovered: Option<Hit>,
    /// Where each piece was drawn last frame.
    pub hits: Vec<(Bounds<Pixels>, Hit)>,
}

impl EditorView {
    /// Shows `blocks` for `owner` in place of what it showed: rows between lines that hold
    /// something other than text. The lines of `blocks` are of the text at buffer `version`. The
    /// text at the top of the view stays where it is as rows come and go; a click on a piece
    /// that has an action comes back as [`EditorEvent::BlockClicked`].
    pub fn set_blocks(
        &mut self,
        owner: SharedString,
        version: u64,
        blocks: Vec<Block>,
        cx: &mut Context<Self>,
    ) {
        if self.put_blocks(Owner::Named(owner), version, blocks) {
            cx.notify();
        }
    }

    /// Takes in how many rows the widgets, named by the ids of their views, need: what a frame
    /// measured. The text at the top of the view stays where it is as they change.
    pub(crate) fn set_widget_rows(&mut self, needs: &[(EntityId, usize)], cx: &mut Context<Self>) {
        let keep = self.top_line();
        let mut changed = false;
        for (view, rows) in needs {
            changed |= self.blocks.set_measured(*view, *rows);
        }
        if changed {
            self.block_ui.hovered = None;
            if self.layout.is_some() && self.fold_ui.anchor.is_none() {
                self.fold_ui.anchor = Some(keep);
            }
            cx.notify();
        }
    }

    /// Moves the focus into a widget from the keyboard, the one way in: Tab, when the cursor
    /// stands at the end of a line that has a widget, with nothing selected, where Tab would only
    /// indent, goes to the first control of the widget; Shift+Tab, when it stands at the start of
    /// the line below a widget, or of one with a widget above it, goes to the last control.
    /// Whether it did; it leaves the focus where it was when the widget has no control to stop at.
    pub(crate) fn enter_widget(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // A widget has the focus when the cursor is still on its line: the keys are its own.
        if !self.focus_handle.is_focused(window) {
            return false;
        }
        let selections = self.editor.selections();
        let head = selections.newest().head;
        if selections.len() != 1 || !selections.newest().is_empty() {
            return false;
        }
        let buffer = self.editor.buffer();
        let point = buffer.offset_to_point(head);
        let edge = if forward {
            buffer.line_len(point.row)
        } else {
            0
        };
        if point.column != edge {
            return false;
        }
        drop(buffer);
        let widget = if forward {
            self.blocks
                .on_line(point.row)
                .find_map(|(_, found)| found.block.focus.clone())
        } else {
            let above = point.row.checked_sub(1).into_iter().flat_map(|row| {
                self.blocks
                    .on_line(row)
                    .filter(|(side, _)| *side == BlockSide::Below)
            });
            self.blocks
                .on_line(point.row)
                .filter(|(side, _)| *side == BlockSide::Above)
                .chain(above)
                .find_map(|(_, found)| found.block.focus.clone())
        };
        let Some((focus, end)) = widget else {
            return false;
        };
        let home = window.focused(cx);
        if forward {
            window.focus(&focus, cx);
            window.focus_next(cx);
        } else {
            // The stop after the last control, from where the one before it is the last control.
            window.focus(&end, cx);
            window.focus_prev(cx);
        }
        if focus.contains_focused(window, cx)
            && !focus.is_focused(window)
            && !end.is_focused(window)
        {
            return true;
        }
        // The widget has nothing to stop at, so the key is left to do what it does in text.
        match home {
            Some(home) => window.focus(&home, cx),
            None => window.focus(&self.focus_handle, cx),
        }
        false
    }

    /// Takes away the blocks of `owner`.
    pub fn clear_blocks(&mut self, owner: &SharedString, cx: &mut Context<Self>) {
        let version = self.editor.buffer().version();
        self.set_blocks(owner.clone(), version, Vec::new(), cx);
    }

    /// Replaces the blocks of `owner` and keeps the line at the top of the view where it is.
    /// Whether anything changed.
    pub(crate) fn put_blocks(&mut self, owner: Owner, version: u64, blocks: Vec<Block>) -> bool {
        let keep = self.top_line();
        let changed = self
            .blocks
            .set(&self.editor.buffer(), owner, version, blocks);
        if changed {
            self.block_ui.hovered = None;
            if self.layout.is_some() && self.fold_ui.anchor.is_none() {
                self.fold_ui.anchor = Some(keep);
            }
        }
        changed
    }

    /// Brings the blocks to the text as it is now.
    pub(crate) fn sync_blocks(&mut self) {
        self.blocks.sync(&self.editor.buffer());
    }

    /// The piece at `position`.
    pub(crate) fn block_hit(&self, position: Point<Pixels>) -> Option<Hit> {
        self.block_ui
            .hits
            .iter()
            .find(|(bounds, _)| bounds.contains(&position))
            .map(|(_, hit)| *hit)
    }

    /// Remembers which piece the pointer is over, which is drawn lit.
    pub(crate) fn track_block_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let over = self.block_hit(position);
        if over != self.block_ui.hovered {
            self.block_ui.hovered = over;
            cx.notify();
        }
    }

    /// A click on a piece: its owner is told.
    pub(crate) fn click_block(&mut self, hit: Hit, cx: &mut Context<Self>) {
        self.dismiss_popups(cx);
        let Some(owner) = self.blocks.owner(hit.set).cloned() else {
            return;
        };
        let block = self.blocks.id_of(hit.set, hit.block).unwrap_or(hit.block);
        cx.emit(match owner {
            Owner::Lens => EditorEvent::CodeLensClicked {
                entry: block,
                item: hit.action,
            },
            Owner::Named(owner) => EditorEvent::BlockClicked {
                owner,
                block,
                action: hit.action,
            },
            Owner::Ghost => return,
        });
    }
}
