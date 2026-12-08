//! Dragging tabs and tab groups over a tab strip: aiming at the gap they
//! would land in, dropping them there, and calling the drag off.

use vireo_ui::gpui::{Bounds, Context, KeyDownEvent, Pixels, Point, Window};

use super::Workspace;
use super::groups::{Place, TabKey};
use crate::drag::{DraggedTab, DraggedTabGroup};
use crate::group::GroupId;
use crate::tab_bar::Dragged;

impl Workspace {
    /// Notes that the tab `key` was picked up, so its strip shows it dimmed
    /// where it came from.
    pub(crate) fn pick_up_tab(&mut self, key: TabKey, cx: &mut Context<Self>) {
        self.area.dragging = Some(key);
        cx.notify();
    }

    /// What the tab `tab` is, as far as strip `group` is concerned: the
    /// place it has there if it comes from it alone. Tabs carried together
    /// always land.
    fn dragged_tab(&self, tab: &DraggedTab, group: GroupId) -> Dragged {
        let from = self
            .area
            .groups
            .locate(&tab.key)
            .filter(|(owner, _)| *owner == group && tab.keys.len() < 2)
            .map(|(_, at)| (at, self.group(group).and_then(|g| g.tab_groups.of(at))));
        Dragged::Tab {
            from,
            pinned: self.is_pinned(tab.key),
        }
    }

    /// The tab group as strip `group` sees it: the place it has there if it
    /// comes from it. A tab group that is gone is not dragged at all.
    fn dragged_tab_group(&self, dragged: &DraggedTabGroup, group: GroupId) -> Option<Dragged> {
        let span = self.group(dragged.group)?.tab_groups.span(dragged.id)?;
        self.group(group)?;
        let from = (dragged.group == group).then_some((span.start, span.end));
        Some(Dragged::Group { from })
    }

    /// Aims `dragged` over the strip of `group` at the pointer, if it is
    /// over the strip, and draws the gap it would land in.
    fn drag_over_strip(
        &mut self,
        group: GroupId,
        dragged: Option<Dragged>,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(strip) = self.area.strips.get(&group) else {
            return;
        };
        let probe = dragged
            .filter(|_| bounds.contains(&position))
            .map(|dragged| (strip.along(position), dragged));
        if strip.point(probe) {
            cx.notify();
        }
    }

    pub(crate) fn drag_tab_over_strip(
        &mut self,
        tab: &DraggedTab,
        group: GroupId,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dragged = self.dragged_tab(tab, group);
        self.drag_over_strip(group, Some(dragged), bounds, position, cx);
    }

    pub(crate) fn drag_tab_group_over_strip(
        &mut self,
        dragged: &DraggedTabGroup,
        group: GroupId,
        bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let dragged = self.dragged_tab_group(dragged, group);
        self.drag_over_strip(group, dragged, bounds, position, cx);
    }

    /// A tab dropped on the strip of `group`, in the gap the pointer is at.
    /// Dropped where it already is, it stays and nothing changes.
    pub(crate) fn drop_tab_on_strip(
        &mut self,
        tab: &DraggedTab,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.area.end_drag();
        let dragged = self.dragged_tab(tab, group);
        let Some(strip) = self.area.strips.get(&group) else {
            return;
        };
        let aim = strip.aim_at(strip.along(window.mouse_position()), dragged);
        if aim.noop {
            cx.notify();
            return;
        }
        let place = Place {
            group,
            index: aim.insertion.index,
            join: aim.insertion.join,
        };
        if window.modifiers().alt {
            // The tabs stay where they are; their documents show here too.
            self.copy_tabs(&tab.keys, place, window, cx);
        } else {
            self.place_tabs(&tab.keys, tab.key, place, window, cx);
        }
    }

    /// A tab group dropped on a strip, which moves it, with all its tabs, to
    /// the gap the pointer is at: within the group it comes from, or into
    /// another one.
    pub(crate) fn drop_tab_group_on_strip(
        &mut self,
        dragged: &DraggedTabGroup,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.area.end_drag();
        let Some(kind) = self.dragged_tab_group(dragged, group) else {
            return;
        };
        let Some(strip) = self.area.strips.get(&group) else {
            return;
        };
        let aim = strip.aim_at(strip.along(window.mouse_position()), kind);
        if aim.noop {
            cx.notify();
            return;
        }
        if dragged.group == group {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.move_tab_group(dragged.id, aim.insertion.index);
                self.save_session(cx);
            }
            cx.notify();
        } else {
            let place = Place::at(group, aim.insertion.index);
            self.move_tab_group_between(dragged.group, dragged.id, place, window, cx);
        }
    }

    /// Calls off a drag when Escape is pressed.
    pub(super) fn cancel_drag_on_escape(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key == "escape" && cx.has_active_drag() && cx.stop_active_drag(window) {
            self.area.end_drag();
            cx.stop_propagation();
            cx.notify();
        }
    }
}
