//! The box a tab group's name is typed in, at the head of the group panel.

use vireo_ui::form::{FieldSize, TextField};
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div,
};
use vireo_ui::menu::Closer;
use vireo_ui::zoom::zoomed;

use super::grid::{NAME_CONTEXT, RevertName};
use crate::group::TabGroupId;

/// The field for the name of tab group `id` of `group`.
///
/// Enter, or closing the panel any other way, gives the group what was
/// typed; Escape closes the panel and leaves the name as it was.
pub(super) struct NameField {
    pub(super) input: Entity<InputState>,
    original: String,
    id: TabGroupId,
    closer: Closer,
    _subscription: Subscription,
}

impl NameField {
    /// A field holding `name`, all of it selected.
    pub(super) fn entity(
        id: TabGroupId,
        name: &str,
        closer: Closer,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Name this group");
            state.set_value(name.to_owned(), window, cx);
            state.set_selected_range(0..name.len(), cx);
            state
        });
        cx.new(|cx| {
            let enter = closer.clone();
            let subscription = cx.subscribe_in(
                &input,
                window,
                move |_, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        Self::close_later(enter.clone(), window, cx);
                    }
                },
            );
            Self {
                input,
                original: name.to_owned(),
                id,
                closer,
                _subscription: subscription,
            }
        })
    }

    /// Puts the name back as it was and closes the panel.
    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let original = self.original.clone();
        self.input
            .update(cx, |state, cx| state.set_value(original, window, cx));
        Self::close_later(self.closer.clone(), window, cx);
    }

    /// Closes the panel once what is being done with the field is over: closing it gives the
    /// group the name typed, which reads the field, and the field cannot be read while it is
    /// still handling the key that closes the panel.
    fn close_later(closer: Closer, window: &mut Window, cx: &mut App) {
        window.defer(cx, move |window, cx| closer.close(window, cx));
    }

    /// What is typed.
    pub(super) fn typed(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
}

impl Render for NameField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(NAME_CONTEXT)
            .on_action(cx.listener(|this, _: &RevertName, window, cx| this.revert(window, cx)))
            .w_full()
            .py(zoomed(4.0))
            .child(
                TextField::new(("tab-group-name", self.id.get() as usize), &self.input)
                    .size(FieldSize::Medium),
            )
    }
}

impl NameField {
    /// The focus handle of the field's input.
    pub(super) fn focus(&self, cx: &App) -> vireo_ui::gpui::FocusHandle {
        self.input.focus_handle(cx)
    }
}
