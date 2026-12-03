//! The state of one tab strip that outlives a frame: its scroll, and the
//! drop being aimed at while something is dragged over it.
//!
//! A strip runs along one axis: the tabs of a group lie side by side along
//! the top of it, or one under another in a list down its side. Everything
//! here works on the position along that axis, so both share it.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use vireo_ui::gpui::{Bounds, Pixels, Point, ScrollHandle, px};

use super::insertion::{
    Dragged, Insertion, Item, Kind, auto_scroll, changes_nothing, insertion_for, scrolled,
};
use crate::group::{Axis, TabGroupId};

/// The longest a frame is taken to last when the strip scrolls, so a stall
/// does not throw it far.
const LONGEST_FRAME: f32 = 0.05;

/// How much of the width of a strip is kept back from the tabs, so that a tab a pixel wider than
/// it was measured does not set the strip scrolling.
const SLACK: f32 = 4.0;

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
    axis: Cell<Option<Axis>>,
    revealed: Cell<Option<usize>>,
    /// Frames left to scroll the revealed tab into view: a tab opened just
    /// now has no place in the strip until it has been laid out once.
    pending: Cell<u8>,
    /// What each child of the scrolling row is, in order.
    kinds: RefCell<Vec<Kind>>,
    /// How many tabs there are.
    tabs: Cell<usize>,
    /// The pointer's place along the strip, and what it carries, while it
    /// is over the strip.
    pointer: Cell<Option<(f32, Dragged)>>,
    aim: Cell<Option<Aim>>,
    /// When the strip last scrolled itself, while it is doing so.
    frame: Cell<Option<Instant>>,
    /// How wide the strip was when the widths of its tabs were last worked out.
    sized_at: Cell<f32>,
}

impl TabStrip {
    pub(crate) fn scroll(&self) -> &ScrollHandle {
        &self.scroll
    }

    /// The axis the strip runs along; the top strip's until it is told.
    fn axis(&self) -> Axis {
        self.axis.get().unwrap_or(Axis::Horizontal)
    }

    /// Records what the strip draws, in order, for `tabs` tabs, along
    /// `axis`. A strip that changes axis starts from its beginning.
    pub(crate) fn set_layout(&self, axis: Axis, kinds: Vec<Kind>, tabs: usize) {
        if self.axis.replace(Some(axis)).is_some_and(|was| was != axis) {
            self.scroll.set_offset(Point::default());
            self.pointer.set(None);
            self.aim.set(None);
        }
        *self.kinds.borrow_mut() = kinds;
        self.tabs.set(tabs);
    }

    /// The place of `point` along the strip, in window coordinates.
    pub(crate) fn along(&self, point: Point<Pixels>) -> f32 {
        match self.axis() {
            Axis::Horizontal => point.x.as_f32(),
            Axis::Vertical => point.y.as_f32(),
        }
    }

    /// The start and end of `bounds` along the strip.
    fn span(&self, bounds: Bounds<Pixels>) -> (f32, f32) {
        match self.axis() {
            Axis::Horizontal => (bounds.left().as_f32(), bounds.right().as_f32()),
            Axis::Vertical => (bounds.top().as_f32(), bounds.bottom().as_f32()),
        }
    }

    /// How far the strip is scrolled along itself; zero or less.
    fn offset(&self) -> f32 {
        self.along(self.scroll.offset())
    }

    /// The most the strip can be scrolled along itself.
    fn max_offset(&self) -> f32 {
        self.along(self.scroll.max_offset())
    }

    /// Scrolls the strip to `offset` along itself.
    fn set_offset(&self, offset: f32) {
        let mut point = self.scroll.offset();
        match self.axis() {
            Axis::Horizontal => point.x = px(offset),
            Axis::Vertical => point.y = px(offset),
        }
        self.scroll.set_offset(point);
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

    /// How wide the strip is as last drawn, in pixels.
    fn width(&self) -> f32 {
        self.scroll.bounds().size.width.as_f32()
    }

    /// How much of the strip's width the tabs and the gaps around them can take, from how it was
    /// last drawn: its width, less what it holds besides the tabs (the labels of tab groups, the
    /// padding at its ends, the room a tab group's capsule takes) and a little slack. `lead` is
    /// the padding at each end, in pixels. None until the strip has been drawn with tabs in it.
    pub(crate) fn room(&self, lead: f32) -> Option<f32> {
        let width = self.width();
        let kinds = self.kinds.borrow();
        let first = self.scroll.bounds_for_item(0)?;
        let last = self.scroll.bounds_for_item(kinds.len().checked_sub(1)?)?;
        let tabs: f32 = kinds
            .iter()
            .enumerate()
            .filter(|(_, kind)| matches!(kind, Kind::Tab { .. }))
            .filter_map(|(child, _)| self.scroll.bounds_for_item(child))
            .map(|bounds| bounds.size.width.as_f32())
            .sum();
        let around = (last.right() - first.left()).as_f32() - tabs;
        (width > 0.0).then_some(width - around - 2.0 * lead - SLACK)
    }

    /// Whether the strip is wider or narrower than when the widths of its tabs were last worked
    /// out, which they follow a frame behind; it remembers the width it has now.
    pub(crate) fn width_moved(&self) -> bool {
        (self.sized_at.replace(self.width()) - self.width()).abs() > 0.5
    }

    /// Pulls the scroll back into range: revealing a tab works from the last
    /// frame's places, which can leave the strip scrolled past its content
    /// once tabs fit again.
    pub(crate) fn clamp(&self) {
        let offset = self.offset();
        let clamped = offset.clamp(-self.max_offset(), 0.0);
        if (clamped - offset).abs() > f32::EPSILON {
            self.set_offset(clamped);
        }
    }

    /// Scrolls the tab at `index` into view when it becomes the active one,
    /// so the strip otherwise stays where the user scrolled it. Returns
    /// whether another frame is needed to finish.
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
        let ((start, end), (view_start, view_end)) =
            (self.span(item), self.span(self.scroll.bounds()));
        start >= view_start && end <= view_end
    }

    /// What the strip draws, with each item's place along the window.
    fn items(&self) -> Vec<Item> {
        let shift = self.offset();
        self.kinds
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(child, kind)| {
                let (start, end) = self.span(self.scroll.bounds_for_item(child)?);
                Some(Item {
                    start: start + shift,
                    end: end + shift,
                    kind: kind.clone(),
                })
            })
            .collect()
    }

    /// The drop that `dragged` would make with the pointer at `at` along
    /// the window.
    pub(crate) fn aim_at(&self, at: f32, dragged: Dragged) -> Aim {
        let insertion = insertion_for(dragged, &self.items(), self.tabs.get(), at);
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
            .map(|(at, dragged)| self.aim_at(at, dragged));
        self.aim.replace(next) != next
    }

    /// The speed the strip scrolls at toward the pointer, if it is over.
    fn speed(&self) -> Option<f32> {
        let (at, _) = self.pointer.get()?;
        let (start, end) = self.span(self.scroll.bounds());
        Some(auto_scroll(at, start, end))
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
            self.set_offset(scrolled(self.offset(), speed, seconds, self.max_offset()));
            // The tabs moved under the pointer, so the gap did.
            self.refresh();
        }
        true
    }

    /// The bar that marks where a drop would land, as its distance from the
    /// strip's start and the tab group the dropped item would join. None
    /// when the drop would change nothing or the gap is out of view.
    pub(crate) fn bar(&self) -> Option<(f32, Option<TabGroupId>)> {
        let aim = self.aim.get().filter(|aim| !aim.noop)?;
        let (start, end) = self.span(self.scroll.bounds());
        let at = aim.insertion.x - start;
        (0.0..=end - start)
            .contains(&at)
            .then_some((at, aim.insertion.join))
    }
}

#[cfg(test)]
mod tests {
    use vireo_ui::gpui::point;

    use super::*;

    #[test]
    fn the_place_along_a_strip_follows_its_axis() {
        let strip = TabStrip::default();
        let pointer = point(px(30.0), px(90.0));
        // A strip is the top one until it is told otherwise.
        assert!((strip.along(pointer) - 30.0).abs() < f32::EPSILON);
        strip.set_layout(Axis::Vertical, Vec::new(), 0);
        assert!((strip.along(pointer) - 90.0).abs() < f32::EPSILON);
        strip.set_layout(Axis::Horizontal, Vec::new(), 0);
        assert!((strip.along(pointer) - 30.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_strip_that_changes_axis_forgets_where_the_pointer_was() {
        let strip = TabStrip::default();
        strip.set_layout(Axis::Horizontal, Vec::new(), 0);
        let tab = Dragged::Tab { from: None };
        strip.point(Some((120.0, tab)));
        assert!(strip.bar().is_none() || strip.aim.get().is_some());
        strip.set_layout(Axis::Vertical, Vec::new(), 0);
        assert!(strip.aim.get().is_none());
        assert!(strip.pointer.get().is_none());
    }

    #[test]
    fn an_empty_strip_takes_a_drop_at_its_start_on_either_axis() {
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let strip = TabStrip::default();
            strip.set_layout(axis, Vec::new(), 0);
            let aim = strip.aim_at(75.0, Dragged::Tab { from: None });
            assert_eq!(aim.insertion.index, 0);
            assert!(!aim.noop);
        }
    }
}
