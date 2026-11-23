//! The size of the bottom panel: dragging its edge, the default size and
//! what is left for the editor.

use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Styled as _, Window, div, px,
};
use vireo_ui::{Edge, Press, ResizeHandle};

use super::{TITLE_BAR_HEIGHT, Workspace};
use crate::status_bar;
use crate::view_state::{BOTTOM_HEIGHT, BOTTOM_HEIGHT_DEFAULT};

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
    /// The editor that was active when the panel was maximized.
    editor: Option<u64>,
    pub(super) resizing: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            height: BOTTOM_HEIGHT_DEFAULT,
            maximized: false,
            editor: None,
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
    /// maximized. `editor` is the active editor now.
    pub(super) fn toggle_maximized(&mut self, open: bool, editor: Option<u64>) {
        self.set_maximized(!(open && self.maximized), editor);
    }

    pub(super) fn set_maximized(&mut self, maximized: bool, editor: Option<u64>) {
        self.maximized = maximized;
        self.editor = editor;
    }

    /// Brings a maximized panel back once another editor is active, as the
    /// one the user went to would stay hidden otherwise.
    pub(super) fn follow_editor(&mut self, editor: Option<u64>) {
        if self.maximized && self.editor != editor {
            self.maximized = false;
        }
    }
}

/// The height between the title bar and the status bar in a window of
/// `window_height`, and where that body ends.
pub(super) fn body_of(window_height: f32) -> (f32, f32) {
    let bottom = window_height - status_bar::HEIGHT;
    (bottom - TITLE_BAR_HEIGHT, bottom)
}

impl Workspace {
    /// The active editor, which the maximized panel waits on.
    pub(super) fn editor_id(&self) -> Option<u64> {
        self.active_editor()
            .map(|editor| editor.entity_id().as_u64())
    }

    /// Whether the panel is open and hides the editor area.
    pub(super) fn panel_fills(&self) -> bool {
        self.bottom.is_some() && self.panel.maximized
    }

    /// Settles the panel's mode before drawing: a maximized panel gives way
    /// to an editor that became active, and the headers learn whether they
    /// are maximized.
    pub(super) fn sync_panel(&mut self, cx: &mut Context<Self>) {
        let editor = self.editor_id();
        self.panel.follow_editor(editor);
        let maximized = self.panel_fills();
        self.problems
            .0
            .update(cx, |panel, cx| panel.set_maximized(maximized, cx));
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |terminal, cx| terminal.set_maximized(maximized, cx));
        }
    }

    /// Registers the commands and pointer listeners of the sidebar, the
    /// bottom panel and the focus between the parts on the workspace's root
    /// element.
    pub(super) fn layout_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::new_terminal))
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::toggle_problems))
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
    /// `body` is the height between the bars.
    pub(super) fn render_panel(
        &self,
        view: AnyElement,
        body: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .relative()
            .when(self.panel.maximized, |panel| panel.flex_1().min_h_0())
            .when(!self.panel.maximized, |panel| {
                panel.flex_none().h(px(self.panel.shown(body)))
            })
            .child(view)
            .child(
                ResizeHandle::new("panel-resize", Edge::Top)
                    .active(self.panel.resizing)
                    .on_press(
                        cx.listener(|this, press: &Press, _, cx| this.press_panel_edge(*press, cx)),
                    ),
            )
    }

    /// The edge being dragged, if any.
    pub(super) fn dragged_edge(&self) -> Option<Edge> {
        if self.sidebar.resizing {
            Some(Edge::Right)
        } else if self.panel.resizing {
            Some(Edge::Top)
        } else {
            None
        }
    }

    /// Ends a drag when the button goes up.
    pub(super) fn end_resize(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragged_edge().is_some() {
            self.sidebar.resizing = false;
            self.panel.resizing = false;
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
            let (body, bottom) = body_of(window.viewport_size().height.as_f32());
            self.panel.drag_to(event.position.y.as_f32(), bottom, body);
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
        body_of(800.0)
    }

    #[test]
    fn body_sits_between_the_bars() {
        let (body, bottom) = window_body();
        assert!((bottom - 776.0).abs() < f32::EPSILON);
        assert!((body - 742.0).abs() < f32::EPSILON);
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
        panel.toggle_maximized(true, Some(1));
        assert!(panel.maximized);
        panel.toggle_maximized(true, Some(1));
        assert!(!panel.maximized);
        assert!((panel.height - 320.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_closed_panel_opens_maximized() {
        let mut panel = Panel::default();
        panel.toggle_maximized(false, None);
        assert!(panel.maximized);
        // A stale flag does not turn the command into a restore.
        panel.toggle_maximized(false, None);
        assert!(panel.maximized);
    }

    #[test]
    fn dragging_or_resetting_brings_a_maximized_panel_back() {
        let (body, bottom) = window_body();
        let mut panel = Panel::default();
        panel.set_maximized(true, None);
        panel.drag_to(bottom - 200.0, bottom, body);
        assert!(!panel.maximized);
        assert!((panel.height - 200.0).abs() < f32::EPSILON);
        panel.set_maximized(true, None);
        panel.reset();
        assert!(!panel.maximized);
    }

    #[test]
    fn another_active_editor_brings_a_maximized_panel_back() {
        let mut panel = Panel::default();
        panel.set_maximized(true, Some(7));
        panel.follow_editor(Some(7));
        assert!(panel.maximized);
        panel.follow_editor(Some(8));
        assert!(!panel.maximized);
        // A panel that is not maximized stays as it is.
        panel.follow_editor(Some(9));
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
