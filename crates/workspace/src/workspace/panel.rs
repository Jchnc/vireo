//! The size of the bottom panel: dragging its edge, the default size and
//! what is left for the editor.

use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Styled as _, Window, div,
};
use vireo_ui::motion::fade_in;
use vireo_ui::{Edge, Press, ResizeHandle};

use super::{TITLE_BAR_HEIGHT, Workspace};
use crate::status_bar;
use crate::view_state::{BOTTOM_HEIGHT, BOTTOM_HEIGHT_DEFAULT};
use vireo_ui::zoom::{self, zoomed};

/// The height the editor area keeps while the panel is dragged taller.
const MIN_EDITOR_HEIGHT: f32 = 120.0;

/// How tall the bottom panel is, whether it fills the body instead and
/// whether its edge is being dragged.
pub(super) struct Panel {
    /// The height the user chose, kept when the window is too short for it.
    pub(super) height: f32,
    /// Whether the panel hides the editor area. The height is kept to come
    /// back to.
    pub(super) maximized: bool,
    pub(super) resizing: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            height: BOTTOM_HEIGHT_DEFAULT,
            maximized: false,
            resizing: false,
        }
    }
}

impl Panel {
    /// The tallest the panel gets in a body of `body` pixels, between the
    /// bars; the editor area keeps [`MIN_EDITOR_HEIGHT`].
    fn max_height(body: f32) -> f32 {
        (body - MIN_EDITOR_HEIGHT).max(*BOTTOM_HEIGHT.start())
    }

    /// The height to draw: the chosen one, within what the window allows.
    pub(super) fn shown(&self, body: f32) -> f32 {
        self.height
            .clamp(*BOTTOM_HEIGHT.start(), Self::max_height(body))
    }

    /// Follows the pointer at `pointer_y` while the panel's top edge is
    /// dragged, which also brings a maximized panel back. `bottom` is where
    /// the panel ends and `body` the height between the bars, both in window
    /// coordinates.
    pub(super) fn drag_to(&mut self, pointer_y: f32, bottom: f32, body: f32) {
        self.maximized = false;
        self.height = (bottom - pointer_y).clamp(*BOTTOM_HEIGHT.start(), Self::max_height(body));
    }

    pub(super) fn reset(&mut self) {
        self.height = BOTTOM_HEIGHT_DEFAULT;
        self.maximized = false;
    }

    /// Maximizes the panel, or brings it back when it is maximized.
    /// `open` is whether the panel shows; one that does not opens
    /// maximized.
    pub(super) fn toggle_maximized(&mut self, open: bool) {
        self.set_maximized(!(open && self.maximized));
    }

    pub(super) fn set_maximized(&mut self, maximized: bool) {
        self.maximized = maximized;
    }
}

/// The height between the title bar and the status bar in a window of
/// `window_height`, and where that body ends.
pub(super) fn body_of(window_height: f32) -> (f32, f32) {
    body_at(window_height, zoom::factor())
}

/// [`body_of`] at the zoom `zoom`: the bars are as tall on screen as the zoom makes them.
fn body_at(window_height: f32, zoom: f32) -> (f32, f32) {
    let bottom = window_height - status_bar::HEIGHT * zoom;
    (bottom - TITLE_BAR_HEIGHT * zoom, bottom)
}

impl Workspace {
    /// Whether the panel is open and hides the editor area.
    pub(super) fn panel_fills(&self) -> bool {
        self.bottom.is_some() && self.panel.maximized
    }

    /// Brings back a maximized panel, which hides the editor area. Every
    /// way an editor becomes visible or active passes through here: tabs
    /// opening or switching, and the editors' own jumps.
    pub(super) fn reveal_editor_area(&mut self, cx: &mut Context<Self>) {
        if self.panel.maximized {
            self.panel.set_maximized(false);
            cx.notify();
        }
    }

    /// Tells the headers whether the panel is maximized before drawing.
    pub(super) fn sync_panel(&mut self, cx: &mut Context<Self>) {
        let maximized = self.panel_fills();
        self.problems
            .0
            .update(cx, |panel, cx| panel.set_maximized(maximized, cx));
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |terminal, cx| terminal.set_maximized(maximized, cx));
        }
        self.debug
            .console
            .update(cx, |console, cx| console.set_maximized(maximized, cx));
        for view in self.sidebar.extension_views.values() {
            view.update(cx, |view, cx| view.set_maximized(maximized, cx));
        }
    }

    /// Registers the commands and pointer listeners of the sidebar, the
    /// bottom panel and the focus between the parts on the workspace's root
    /// element.
    pub(super) fn layout_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::new_terminal))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_problems))
            .on_action(cx.listener(Self::show_panel_view))
            .on_action(cx.listener(Self::close_bottom_panel))
            .on_action(cx.listener(Self::toggle_maximized_panel))
            .on_action(cx.listener(Self::focus_active_editor))
            .on_action(cx.listener(Self::focus_terminal))
            .on_action(cx.listener(Self::focus_problems))
            .on_action(cx.listener(Self::focus_next_part))
            .on_action(cx.listener(Self::focus_previous_part))
            .on_mouse_move(cx.listener(Self::resize_sidebar))
            .on_mouse_move(cx.listener(Self::resize_panel))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_resize))
    }

    /// The bottom panel around `view`, with the handle on its top edge.
    /// `body` is the height between the bars, in pixels of the window.
    pub(super) fn render_panel(
        &self,
        view: AnyElement,
        body: f32,
        reveal: Option<u32>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panel = div()
            .relative()
            .when(self.panel.maximized, |panel| panel.flex_1().min_h_0())
            .when(!self.panel.maximized, |panel| {
                panel
                    .flex_none()
                    .h(zoomed(self.panel.shown(body / zoom::factor())))
            })
            .child(view)
            .child(
                ResizeHandle::new("panel-resize", Edge::Top)
                    .active(self.panel.resizing)
                    .on_press(
                        cx.listener(|this, press: &Press, _, cx| this.press_panel_edge(*press, cx)),
                    ),
            );
        // Shown again after being hidden, the panel fades in.
        match reveal {
            Some(times) => fade_in(panel, ("panel-in", times)).into_any_element(),
            None => panel.into_any_element(),
        }
    }

    /// The edge being dragged, if any.
    pub(super) fn dragged_edge(&self) -> Option<Edge> {
        if self.sidebar.resizing {
            Some(Edge::Right)
        } else if self.panel.resizing {
            Some(Edge::Top)
        } else if self.preview_resizing {
            Some(Edge::Left)
        } else if self.area.list.resizing.is_some() {
            Some(Edge::Right)
        } else {
            None
        }
    }

    /// Ends a drag when the button goes up.
    pub(super) fn end_resize(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragged_edge().is_some() {
            self.sidebar.resizing = false;
            self.panel.resizing = false;
            self.preview_resizing = false;
            self.end_tab_list_resize();
            cx.notify();
        }
    }

    /// Reacts to a press on the panel's top edge: a drag starts, a double
    /// click restores the default height.
    pub(super) fn press_panel_edge(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.panel.resizing = true,
            Press::Reset => self.panel.reset(),
        }
        cx.notify();
    }

    /// Follows the pointer while the panel's edge is dragged. Registered on
    /// the workspace root so the drag keeps working past the handle.
    pub(super) fn resize_panel(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panel.resizing {
            return;
        }
        if event.dragging() {
            // The panel keeps its height at a zoom of one: the pointer and the window are not.
            let zoom = zoom::factor();
            let (body, bottom) = body_of(window.viewport_size().height.as_f32());
            self.panel
                .drag_to(event.position.y.as_f32() / zoom, bottom / zoom, body / zoom);
        } else {
            self.panel.resizing = false;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An 800 px window: 34 px of title bar, 24 px of status bar.
    fn window_body() -> (f32, f32) {
        body_at(800.0, 1.0)
    }

    #[test]
    fn body_sits_between_the_bars() {
        let (body, bottom) = window_body();
        assert!((bottom - 776.0).abs() < f32::EPSILON);
        assert!((body - 742.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_bars_are_taller_when_zoomed() {
        let (body, bottom) = body_at(800.0, 1.5);
        assert!((bottom - 764.0).abs() < 0.001);
        assert!((body - 713.0).abs() < 0.001);
    }

    #[test]
    fn dragging_up_makes_the_panel_taller() {
        let (body, bottom) = window_body();
        let mut panel = Panel::default();
        panel.drag_to(bottom - 300.0, bottom, body);
        assert!((panel.height - 300.0).abs() < f32::EPSILON);
    }

    #[test]
    fn dragging_keeps_the_panel_within_its_limits() {
        let (body, bottom) = window_body();
        let mut panel = Panel::default();
        panel.drag_to(bottom + 50.0, bottom, body);
        assert!((panel.height - 100.0).abs() < f32::EPSILON);
        panel.drag_to(0.0, bottom, body);
        assert!((panel.height - (body - MIN_EDITOR_HEIGHT)).abs() < f32::EPSILON);
    }

    #[test]
    fn a_short_window_shrinks_the_panel_without_forgetting_its_height() {
        let panel = Panel {
            height: 500.0,
            ..Panel::default()
        };
        assert!((panel.shown(400.0) - 280.0).abs() < f32::EPSILON);
        assert!((panel.shown(742.0) - 500.0).abs() < f32::EPSILON);
        assert!((panel.height - 500.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_tiny_window_still_shows_the_least_height() {
        let panel = Panel::default();
        assert!((panel.shown(50.0) - 100.0).abs() < f32::EPSILON);
    }

    #[test]
    fn maximizing_keeps_the_height_to_come_back_to() {
        let mut panel = Panel {
            height: 320.0,
            ..Panel::default()
        };
        panel.toggle_maximized(true);
        assert!(panel.maximized);
        panel.toggle_maximized(true);
        assert!(!panel.maximized);
        assert!((panel.height - 320.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_closed_panel_opens_maximized() {
        let mut panel = Panel::default();
        panel.toggle_maximized(false);
        assert!(panel.maximized);
        // A stale flag does not turn the command into a restore.
        panel.toggle_maximized(false);
        assert!(panel.maximized);
    }

    #[test]
    fn dragging_or_resetting_brings_a_maximized_panel_back() {
        let (body, bottom) = window_body();
        let mut panel = Panel::default();
        panel.set_maximized(true);
        panel.drag_to(bottom - 200.0, bottom, body);
        assert!(!panel.maximized);
        assert!((panel.height - 200.0).abs() < f32::EPSILON);
        panel.set_maximized(true);
        panel.reset();
        assert!(!panel.maximized);
    }

    #[test]
    fn reset_restores_the_default_height() {
        let mut panel = Panel {
            height: 640.0,
            ..Panel::default()
        };
        panel.reset();
        assert!((panel.height - BOTTOM_HEIGHT_DEFAULT).abs() < f32::EPSILON);
    }
}
