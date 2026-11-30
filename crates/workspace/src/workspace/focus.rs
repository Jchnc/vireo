//! Moving the keyboard focus between the parts of the window: the sidebar,
//! the editor and the bottom panel.

use vireo_ui::gpui::{Context, FocusHandle, Focusable as _, Window};

use super::Workspace;
use crate::actions::{
    FocusActiveEditor, FocusNextPart, FocusPreviousPart, FocusProblems, FocusTerminal,
};
use crate::bottom_tabs::Tab;

/// A part of the window that can hold the focus, in the order the focus
/// cycles through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Sidebar,
    Editor,
    Panel,
}

impl Part {
    const ORDER: [Self; 3] = [Self::Sidebar, Self::Editor, Self::Panel];

    /// The part the focus goes to from this one, skipping those `shown`
    /// rejects; `None` when no other part shows.
    pub(super) fn step(self, forward: bool, shown: impl Fn(Self) -> bool) -> Option<Self> {
        let at = Self::ORDER.iter().position(|part| *part == self)?;
        let count = Self::ORDER.len();
        (1..count)
            .map(|distance| {
                let distance = if forward { distance } else { count - distance };
                Self::ORDER[(at + distance) % count]
            })
            .find(|part| shown(*part))
    }
}

impl Workspace {
    /// The part holding the focus; the editor when it is outside all of
    /// them, as in the title bar.
    fn focused_part(&self, window: &Window, cx: &Context<Self>) -> Part {
        if self
            .bottom_handle(cx)
            .is_some_and(|handle| handle.contains_focused(window, cx))
        {
            Part::Panel
        } else if self.sidebar.visible && self.sidebar.focus.contains_focused(window, cx) {
            Part::Sidebar
        } else {
            Part::Editor
        }
    }

    fn part_shown(&self, part: Part) -> bool {
        match part {
            Part::Sidebar => self.sidebar.visible,
            Part::Editor => !self.panel_fills(),
            Part::Panel => self.bottom.is_some(),
        }
    }

    fn focus_part(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        match part {
            Part::Sidebar => self.focus_sidebar(window, cx),
            Part::Editor => self.focus_active(window, cx),
            Part::Panel => self.focus_bottom(window, cx),
        }
    }

    fn step_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.focused_part(window, cx);
        if let Some(part) = from.step(forward, |part| self.part_shown(part)) {
            self.focus_part(part, window, cx);
        }
    }

    pub(super) fn focus_next_part(
        &mut self,
        _: &FocusNextPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_focus(true, window, cx);
    }

    pub(super) fn focus_previous_part(
        &mut self,
        _: &FocusPreviousPart,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_focus(false, window, cx);
    }

    /// Focuses the editor, bringing back a maximized panel that hides it.
    pub(super) fn focus_active_editor(
        &mut self,
        _: &FocusActiveEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel.set_maximized(false);
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Focuses the terminal, showing the panel and starting a shell first
    /// when needed.
    pub(super) fn focus_terminal(
        &mut self,
        _: &FocusTerminal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_terminal(window, cx);
        self.show_terminal(window, cx);
    }

    /// Focuses the problems, showing the panel first when needed.
    pub(super) fn focus_problems(
        &mut self,
        _: &FocusProblems,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_problems(window, cx);
    }

    /// The focus handle of the view the panel shows, when it is open.
    pub(super) fn bottom_handle(&self, cx: &Context<Self>) -> Option<FocusHandle> {
        match self.bottom? {
            Tab::Terminal => self
                .terminal
                .as_ref()
                .map(|(terminal, _)| terminal.focus_handle(cx)),
            Tab::Problems => Some(self.problems.0.focus_handle(cx)),
            Tab::DebugConsole => Some(self.debug.console.focus_handle(cx)),
            Tab::Extension(view) => self
                .sidebar
                .extension_views
                .get(&view)
                .map(|view| view.focus_handle(cx)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(_: Part) -> bool {
        true
    }

    #[test]
    fn the_focus_cycles_through_the_parts_in_layout_order() {
        assert_eq!(Part::Sidebar.step(true, all), Some(Part::Editor));
        assert_eq!(Part::Editor.step(true, all), Some(Part::Panel));
        assert_eq!(Part::Panel.step(true, all), Some(Part::Sidebar));
    }

    #[test]
    fn the_focus_cycles_backwards_too() {
        assert_eq!(Part::Sidebar.step(false, all), Some(Part::Panel));
        assert_eq!(Part::Panel.step(false, all), Some(Part::Editor));
        assert_eq!(Part::Editor.step(false, all), Some(Part::Sidebar));
    }

    #[test]
    fn parts_that_are_hidden_are_skipped() {
        let no_sidebar = |part| part != Part::Sidebar;
        assert_eq!(Part::Panel.step(true, no_sidebar), Some(Part::Editor));
        assert_eq!(Part::Editor.step(false, no_sidebar), Some(Part::Panel));
        let no_editor = |part| part != Part::Editor;
        assert_eq!(Part::Sidebar.step(true, no_editor), Some(Part::Panel));
        assert_eq!(Part::Panel.step(false, no_editor), Some(Part::Sidebar));
    }

    #[test]
    fn a_lone_part_has_nowhere_to_go() {
        let only_editor = |part| part == Part::Editor;
        assert_eq!(Part::Editor.step(true, only_editor), None);
        assert_eq!(Part::Editor.step(false, only_editor), None);
    }

    #[test]
    fn the_focus_leaves_a_part_that_just_closed() {
        // Focus stuck in a hidden sidebar still moves on.
        let no_sidebar = |part| part != Part::Sidebar;
        assert_eq!(Part::Sidebar.step(true, no_sidebar), Some(Part::Editor));
        assert_eq!(Part::Sidebar.step(false, no_sidebar), Some(Part::Panel));
    }
}
