//! Chips as the cursor meets them: a chip is one character that can be selected, passed over
//! and deleted as a whole, though the words it stands for are several.
//!
//! How a chip is laid out and drawn is the display map's and the element's; this is what
//! editing does with it.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use vireo_editor_core::{Editor, Selections};
use vireo_ui::gpui::{App, Context, MouseButton, MouseDownEvent, Pixels, Point, Window};
use vireo_ui::menu::Menu;

use crate::actions::{Backspace, Delete};
use crate::inlays::Chip;
use crate::view::{EditorEvent, EditorView};

/// How the text of a copy is rewritten before it is put on the clipboard.
pub type CopyFilter = Arc<dyn Fn(&str) -> String>;

/// The menu of the chip whose words are the byte range given, which a right click on it opens.
pub type ChipMenu = Rc<dyn Fn(Range<usize>, &mut Window, &mut App) -> Menu>;

/// Where a cursor at `offset` is once it is kept off the inside of the chips, `chips` being
/// sorted. `before` is where it was, which tells which way it was going: a cursor that went
/// into a chip from its start leaves at its end, and one that came from its end, at its
/// start. With no direction to go by it takes the nearer edge.
pub(crate) fn snapped(offset: usize, before: Option<usize>, chips: &[Chip]) -> usize {
    let after = chips.partition_point(|chip| chip.offset < offset);
    let Some(chip) = after.checked_sub(1).map(|at| &chips[at]) else {
        return offset;
    };
    let end = chip.offset + chip.len;
    if offset >= end {
        return offset;
    }
    match before {
        Some(before) if before <= chip.offset => end,
        Some(before) if before >= end => chip.offset,
        _ if (offset - chip.offset) * 2 >= chip.len => end,
        _ => chip.offset,
    }
}

/// The chip that ends at `offset` when `backward` and begins there otherwise.
pub(crate) fn chip_beside(chips: &[Chip], offset: usize, backward: bool) -> Option<Range<usize>> {
    chips
        .iter()
        .find(|chip| {
            if backward {
                chip.offset + chip.len == offset
            } else {
                chip.offset == offset
            }
        })
        .map(|chip| chip.offset..chip.offset + chip.len)
}

impl EditorView {
    /// Replaces the chips: stretches of the text drawn as small labels with an icon in place
    /// of their words. Offsets refer to the text at buffer `version`; later edits move them
    /// along, and a chip whose words an edit touched is dropped, to be made again by whoever
    /// reads the text.
    pub fn set_chips(&mut self, version: u64, chips: Vec<Chip>, cx: &mut Context<Self>) {
        if self.inlays.set_chips(&self.editor.buffer(), version, chips) {
            cx.notify();
        }
    }

    /// Rewrites the text a copy or a cut puts on the clipboard, as with a reference to a file,
    /// whose chip is copied as the `@file:line` that makes it again.
    pub fn set_copy_filter(&mut self, filter: Option<CopyFilter>) {
        self.copy_filter = filter;
    }

    /// Gives the chips a menu, which a right click on one opens in place of the editor's own.
    pub fn set_chip_menu(&mut self, menu: Option<ChipMenu>) {
        self.chip_menu = menu;
    }

    /// The menu of the chip under `position` and its words, when the pointer is on a chip that
    /// has a menu.
    pub(crate) fn chip_menu_for(
        &self,
        position: Point<Pixels>,
    ) -> Option<(ChipMenu, Range<usize>)> {
        let build = self.chip_menu.clone()?;
        let words = self
            .chip_hit(position)
            .and_then(|index| self.chip_words(index))?;
        Some((build, words))
    }

    /// Keeps every cursor and selection edge off the inside of a chip, after `before` moved.
    pub(crate) fn keep_off_chips(&mut self, before: Option<&Selections>) {
        if self.inlays.chips().is_empty() {
            return;
        }
        self.inlays.sync(&self.editor.buffer());
        let chips = self.inlays.chips();
        let now = self.editor.selections();
        let same = before.filter(|before| before.len() == now.len());
        let mut moved = false;
        let ranges: Vec<(usize, usize)> = now
            .iter()
            .enumerate()
            .map(|(index, selection)| {
                let prior = same.and_then(|before| before.iter().nth(index));
                let head = snapped(selection.head, prior.map(|prior| prior.head), chips);
                let anchor = if selection.is_empty() {
                    head
                } else {
                    snapped(selection.anchor, None, chips)
                };
                moved |= head != selection.head || anchor != selection.anchor;
                (anchor, head)
            })
            .collect();
        if moved {
            let newest = now.newest_index();
            self.editor.restore_selections(&ranges, newest);
        }
    }

    /// What Backspace and Delete do beside a chip: the first press selects it, which shows
    /// what the second takes away. Whether it was one that did.
    pub(crate) fn select_chip_beside(
        &mut self,
        backward: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.inlays.sync(&self.editor.buffer());
        let selections = self.editor.selections();
        let newest = selections.newest();
        if selections.len() != 1 || !newest.is_empty() {
            return false;
        }
        let Some(words) = chip_beside(self.inlays.chips(), newest.head, backward) else {
            return false;
        };
        self.apply(window, cx, |editor| {
            editor.restore_selections(&[(words.start, words.end)], 0);
        });
        true
    }

    /// Backspace: beside a chip it selects the chip, which the next one takes away.
    pub(crate) fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if !self.select_chip_beside(true, window, cx) {
            self.apply(window, cx, Editor::backspace);
        }
    }

    /// Delete: the same, for a chip that starts at the cursor.
    pub(crate) fn delete_forward(
        &mut self,
        _: &Delete,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.select_chip_beside(false, window, cx) {
            self.apply(window, cx, Editor::delete);
        }
    }

    /// Opens the chip under the pointer when a click is on one, and whether it was: the left
    /// button opens it, and the middle button or the command key held beside it asks for it to
    /// open to the side.
    pub(crate) fn click_chip(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(words) = self
            .chip_hit(event.position)
            .and_then(|index| self.chip_words(index))
        else {
            return false;
        };
        let side = if cfg!(target_os = "macos") {
            event.modifiers.platform
        } else {
            event.modifiers.control
        };
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::ChipClicked {
            words,
            alternate: event.button == MouseButton::Middle || side,
        });
        true
    }

    /// The copy or cut text, rewritten when a filter says so.
    pub(crate) fn filtered_copy(&self, text: String) -> String {
        match &self.copy_filter {
            Some(filter) => filter(&text),
            None => text,
        }
    }
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::{SharedString, hsla};

    use super::*;
    use crate::inlays::{ChipLook, ChipTone};

    fn chip(offset: usize, len: usize) -> Chip {
        Chip {
            offset,
            len,
            label: "x".into(),
            look: ChipLook {
                icon: SharedString::default(),
                tint: hsla(0.0, 0.0, 0.0, 1.0),
                tone: ChipTone::Normal,
                tip: SharedString::default(),
            },
        }
    }

    #[test]
    fn a_cursor_outside_the_chips_stays_where_it_is() {
        let chips = [chip(10, 20)];
        for offset in [0, 9, 10, 30, 31, 100] {
            assert_eq!(snapped(offset, None, &chips), offset);
        }
        assert_eq!(snapped(5, None, &[]), 5);
    }

    #[test]
    fn a_cursor_that_steps_in_passes_over_in_the_way_it_went() {
        let chips = [chip(10, 20)];
        // Right, from the start: one byte on is inside, and it goes to the end.
        assert_eq!(snapped(11, Some(10), &chips), 30);
        // Left, from the end.
        assert_eq!(snapped(29, Some(30), &chips), 10);
    }

    #[test]
    fn a_cursor_with_no_direction_takes_the_nearer_edge() {
        let chips = [chip(10, 20)];
        assert_eq!(snapped(12, None, &chips), 10);
        assert_eq!(snapped(25, None, &chips), 30);
        assert_eq!(snapped(20, None, &chips), 30);
    }

    #[test]
    fn the_chip_beside_a_cursor_is_the_one_that_ends_or_starts_there() {
        let chips = [chip(0, 4), chip(10, 20), chip(30, 5)];
        assert_eq!(chip_beside(&chips, 30, true), Some(10..30));
        assert_eq!(chip_beside(&chips, 30, false), Some(30..35));
        assert_eq!(chip_beside(&chips, 4, true), Some(0..4));
        assert_eq!(chip_beside(&chips, 5, true), None);
        assert_eq!(chip_beside(&chips, 0, true), None);
    }
}
