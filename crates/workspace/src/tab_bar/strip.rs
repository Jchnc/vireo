//! The state of one tab strip that outlives a frame: its scroll, and the
//! drop being aimed at while something is dragged over it.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use vireo_ui::gpui::{Pixels, ScrollHandle, px};

use super::insertion::{
    Dragged, Insertion, Item, Kind, auto_scroll, changes_nothing, insertion_for, scrolled,
};
use crate::group::TabGroupId;

/// The longest a frame is taken to last when the strip scrolls, so a stall
/// does not throw it far.
const LONGEST_FRAME: f32 = 0.05;

/// Where a drop would land, as of the last time the pointer moved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Aim {
    pub insertion: Insertion,
    pub dragged: Dragged,
    /// Whether dropping there would change nothing.
    pub noop: bool,
}

/// The scroll of a tab strip, and what is dragged over it.
#[derive(Default)]
pub(crate) struct TabStrip {
    scroll: ScrollHandle,
    revealed: Cell<Option<usize>>,
    /// Frames left to scroll the revealed tab into view: a tab opened just
    /// now has no place in the strip until it has been laid out once.
    pending: Cell<u8>,
    /// What each child of the scrolling row is, in order.
    kinds: RefCell<Vec<Kind>>,
    /// How many tabs there are.
    tabs: Cell<usize>,
    /// The pointer's place along the window, and what it carries, while it
    /// is over the strip.
    pointer: Cell<Option<(f32, Dragged)>>,
    aim: Cell<Option<Aim>>,
    /// When the strip last scrolled itself, while it is doing so.
    frame: Cell<Option<Instant>>,
}

impl TabStrip {
    pub(crate) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// Records what the strip draws, in order, for `tabs` tabs.
    pub(crate) fn set_layout(&self, kinds: Vec<Kind>, tabs: usize) {
        *self.kinds.borrow_mut() = kinds;
        self.tabs.set(tabs);
    }

    /// The place of the tab at `index` among what the strip draws.
    fn child_of(&self, index: usize) -> Option<usize> {
        self.kinds
            .borrow()
            .iter()
            .position(|kind| matches!(kind, Kind::Tab { index: at, .. } if *at == index))
    }

    /// The width the tab at `index` had when last drawn.
    pub(crate) fn tab_width(&self, index: usize) -> Option<Pixels> {
        let bounds = self.scroll.bounds_for_item(self.child_of(index)?)?;
        Some(bounds.size.width)
    }

    /// The width the label of tab group `id` had when last drawn.
    pub(crate) fn label_width(&self, id: TabGroupId) -> Option<Pixels> {
        let child = self
            .kinds
            .borrow()
            .iter()
            .position(|kind| matches!(kind, Kind::Label { group, .. } if *group == id))?;
        Some(self.scroll.bounds_for_item(child)?.size.width)
    }

    /// Scrolls the tab at `index` into view when it becomes the active one,
    /// so the strip otherwise stays where the user scrolled it. Returns
    /// whether another frame is needed to finish.
    /// Pulls the scroll back into range: revealing a tab works from the last
    /// frame's places, which can leave the strip scrolled past its content
    /// once tabs fit again.
    pub(crate) fn clamp(&self) {
        let max = self.scroll.max_offset().x.as_f32();
        let mut offset = self.scroll.offset();
        let clamped = offset.x.as_f32().clamp(-max, 0.0);
        if (clamped - offset.x.as_f32()).abs() > f32::EPSILON {
            offset.x = px(clamped);
            self.scroll.set_offset(offset);
        }
    }

    pub(crate) fn reveal(&self, index: usize) -> bool {
        if self.revealed.replace(Some(index)) != Some(index) {
            self.pending.set(2);
        }
        let pending = self.pending.get();
        if pending > 0 {
            self.pending.set(pending - 1);
            if let Some(child) = self.child_of(index)
                && !self.shows(child)
            {
                self.scroll.scroll_to_item(child);
            }
        }
        self.pending.get() > 0
    }

    /// Whether strip child `child` is entirely in view. Scrolling to a tab
    /// that already shows would leave the strip past its end when the tabs
    /// fit, as the scroll it asks for is not kept within range.
    fn shows(&self, child: usize) -> bool {
        let Some(item) = self.scroll.bounds_for_item(child) else {
            return false;
        };
        let view = self.scroll.bounds();
        item.left() >= view.left() && item.right() <= view.right()
    }

    /// What the strip draws, with each item's place along the window.
    fn items(&self) -> Vec<Item> {
        let shift = self.scroll.offset().x.as_f32();
        self.kinds
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(child, kind)| {
                let bounds = self.scroll.bounds_for_item(child)?;
                Some(Item {
                    left: bounds.left().as_f32() + shift,
                    right: bounds.right().as_f32() + shift,
                    kind: kind.clone(),
                })
            })
            .collect()
    }

    /// The drop that `dragged` would make with the pointer at window
    /// position `x`.
    pub(crate) fn aim_at(&self, x: f32, dragged: Dragged) -> Aim {
        let insertion = insertion_for(dragged, &self.items(), self.tabs.get(), x);
        Aim {
            insertion,
            dragged,
            noop: changes_nothing(dragged, &insertion),
        }
    }

    /// Aims at the pointer at `probe`, or away from the strip when `None`.
    /// Returns whether the strip has to be drawn again.
    pub(crate) fn point(&self, probe: Option<(f32, Dragged)>) -> bool {
        let was_scrolling = self.frame.get().is_some();
        self.pointer.set(probe);
        let changed = self.refresh();
        changed || (!was_scrolling && self.speed().is_some_and(|speed| speed != 0.0))
    }

    /// Aims again from the pointer's last place, and whether that moved.
    fn refresh(&self) -> bool {
        let next = self
            .pointer
            .get()
            .map(|(x, dragged)| self.aim_at(x, dragged));
        self.aim.replace(next) != next
    }

    /// The speed the strip scrolls at toward the pointer, if it is over.
    fn speed(&self) -> Option<f32> {
        let (x, _) = self.pointer.get()?;
        let bounds = self.scroll.bounds();
        Some(auto_scroll(
            x,
            bounds.left().as_f32(),
            bounds.right().as_f32(),
        ))
    }

    /// Scrolls toward the pointer by the time since the last frame. Returns
    /// whether it is scrolling, and so needs another frame.
    pub(crate) fn autoscroll(&self) -> bool {
        let speed = self.speed().unwrap_or_default();
        let now = Instant::now();
        let last = self.frame.replace((speed != 0.0).then_some(now));
        if speed == 0.0 {
            return false;
        }
        if let Some(last) = last {
            let seconds = now.duration_since(last).as_secs_f32().min(LONGEST_FRAME);
            let mut offset = self.scroll.offset();
            offset.x = px(scrolled(
                offset.x.as_f32(),
                speed,
                seconds,
                self.scroll.max_offset().x.as_f32(),
            ));
            self.scroll.set_offset(offset);
            // The tabs moved under the pointer, so the gap did.
            self.refresh();
        }
        true
    }

    /// The bar that marks where a drop would land, as its distance from the
    /// strip's left edge and the tab group the dropped item would join.
    /// None when the drop would change nothing or the gap is out of view.
    pub(crate) fn bar(&self) -> Option<(f32, Option<TabGroupId>)> {
        let aim = self.aim.get().filter(|aim| !aim.noop)?;
        let bounds = self.scroll.bounds();
        let x = aim.insertion.x - bounds.left().as_f32();
        (0.0..=bounds.size.width.as_f32())
            .contains(&x)
            .then_some((x, aim.insertion.join))
    }
}
