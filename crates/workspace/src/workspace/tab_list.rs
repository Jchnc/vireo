//! The width of the list of tabs down the side of a group, and dragging its
//! edge to change it.
//!
//! One width serves every group, so lists line up when groups sit side by
//! side; it is remembered with the rest of the layout.

use vireo_ui::Press;
use vireo_ui::gpui::{Bounds, Context, MouseMoveEvent, Pixels, Window};

use super::Workspace;
use super::groups::Spot;
use crate::group::GroupId;
use crate::view_state::{TAB_LIST_WIDTH, TAB_LIST_WIDTH_DEFAULT};

/// What the window keeps of its lists of tabs.
pub(super) struct TabList {
    /// How wide each list is, in pixels.
    pub(super) width: f32,
    /// The group whose list has its edge being dragged.
    pub(super) resizing: Option<GroupId>,
}

impl Default for TabList {
    fn default() -> Self {
        Self {
            width: TAB_LIST_WIDTH_DEFAULT,
            resizing: None,
        }
    }
}

/// `width` kept within what a list can be.
pub(crate) fn clamp_width(width: f32) -> f32 {
    width.clamp(*TAB_LIST_WIDTH.start(), *TAB_LIST_WIDTH.end())
}

impl Workspace {
    /// How wide the lists of tabs are.
    pub(crate) fn tab_list_width(&self) -> f32 {
        self.area.list.width
    }

    /// The group whose list is being resized.
    pub(crate) fn resizing_tab_list(&self) -> Option<GroupId> {
        self.area.list.resizing
    }

    /// Makes a function that notes where the list of `group` was drawn, as
    /// a drag of its edge needs to turn the pointer into a width.
    pub(crate) fn tab_list_measurer(&self, group: GroupId) -> impl Fn(Bounds<Pixels>) + 'static {
        let measured = self.area.measured.clone();
        move |bounds| measured.set(Spot::TabList(group), bounds)
    }

    /// Reacts to a press on the edge of the list of `group`: a drag starts,
    /// a double click restores the default width.
    pub(crate) fn press_tab_list_edge(
        &mut self,
        group: GroupId,
        press: Press,
        cx: &mut Context<Self>,
    ) {
        match press {
            Press::Drag => self.area.list.resizing = Some(group),
            Press::Reset => {
                self.area.list.width = TAB_LIST_WIDTH_DEFAULT;
                self.save_session(cx);
            }
        }
        cx.notify();
    }

    /// Follows the pointer while the edge of a list is dragged. Registered
    /// on the workspace root so the drag goes on past the handle.
    pub(super) fn resize_tab_list(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(group) = self.area.list.resizing else {
            return;
        };
        if event.dragging() {
            if let Some(bounds) = self.area.measured.get(&Spot::TabList(group)) {
                // The width is kept as it is at a zoom of one, which the pointer is not.
                let dragged = (event.position.x - bounds.origin.x).as_f32();
                self.area.list.width = clamp_width(dragged / vireo_ui::zoom::factor());
            }
        } else {
            self.area.list.resizing = None;
        }
        cx.notify();
    }

    /// Ends the drag of a list's edge, as the button goes up.
    pub(super) fn end_tab_list_resize(&mut self) {
        self.area.list.resizing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_two_hundred_pixels_wide_until_dragged() {
        assert!((TabList::default().width - 200.0).abs() < f32::EPSILON);
        assert!(TabList::default().resizing.is_none());
    }

    #[test]
    fn a_list_stays_within_its_limits() {
        assert!((clamp_width(10.0) - *TAB_LIST_WIDTH.start()).abs() < f32::EPSILON);
        assert!((clamp_width(5000.0) - *TAB_LIST_WIDTH.end()).abs() < f32::EPSILON);
        assert!((clamp_width(260.0) - 260.0).abs() < f32::EPSILON);
    }
}
