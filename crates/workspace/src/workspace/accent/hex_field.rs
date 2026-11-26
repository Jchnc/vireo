//! The field of the accent menu in which a hex code is typed, with the color it makes.
//!
//! The window wears the color while it is typed, which says what it would be before it is
//! chosen. Enter, or the button beside the field, chooses it.

use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::{
    App, AppContext as _, ClickEvent, Context, Entity, Focusable as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, WeakEntity, Window, div,
};
use vireo_ui::menu::Closer;
use vireo_ui::swatch;
use vireo_ui::zoom::zoomed;

use super::typed_value;
use crate::accent::{Accent, is_dark};
use crate::workspace::Workspace;

/// The width of the dot that shows the typed color, at a zoom of one.
const DOT: f32 = 14.0;

/// A field for a hex code such as `#5b8def`.
pub(super) struct HexField {
    input: Entity<InputState>,
    window: WeakEntity<Workspace>,
    /// Closes the menu the field is in once a color is chosen.
    closer: Closer,
    /// Whether the last attempt to choose was refused, which shows until the text changes.
    refused: bool,
    _events: Subscription,
}

impl HexField {
    /// A field that holds the hex code of `current`, the accent in use, for the window `window`.
    pub fn new(
        window: WeakEntity<Workspace>,
        closer: Closer,
        current: Option<Accent>,
        view: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut input = InputState::new(view, cx).placeholder("#5b8def");
            if let Some(current) = current {
                input.set_value(current.hex(), view, cx);
            }
            input
        });
        let events = cx.subscribe_in(&input, view, Self::input_event);
        Self {
            input,
            window,
            closer,
            refused: false,
            _events: events,
        }
    }

    /// What keeps the focus while the field is the one in use.
    pub fn focus_handle(&self, cx: &App) -> vireo_ui::gpui::FocusHandle {
        self.input.focus_handle(cx)
    }

    /// The text of the field.
    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// The color the text makes, if it makes one.
    fn typed(&self, cx: &App) -> Option<Accent> {
        Accent::from_hex(&self.text(cx))
    }

    fn input_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.refused = false;
                let shown = self.typed(cx);
                let _ = self
                    .window
                    .update(cx, |workspace, cx| workspace.preview_accent(shown, cx));
                cx.notify();
            }
            InputEvent::PressEnter { .. } => self.choose(window, cx),
            _ => {}
        }
    }

    /// Gives the window the color that is typed, and closes the menu; a text that is no color
    /// is marked instead.
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = typed_value(&self.text(cx)) else {
            self.refused = true;
            cx.notify();
            return;
        };
        let _ = self.window.update(cx, |workspace, cx| {
            workspace.save_accent(&value, window, cx);
        });
        self.closer.close(window, cx);
    }
}

impl Render for HexField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let typed = self.typed(cx);
        let dark = is_dark(cx);
        let theme = cx.theme();
        // The color it makes, or an empty ring while there is none.
        let preview = match typed {
            Some(accent) => swatch::dot(DOT, accent.color(dark)),
            None => swatch::dot(DOT, theme.transparent)
                .border_1()
                .border_color(theme.muted_foreground.opacity(0.5)),
        };
        let apply = IconButton::new("accent-hex-apply", IconName::Check)
            .inside(FieldSize::Small)
            .disabled(typed.is_none())
            .tooltip("Use this color")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.choose(window, cx)));
        h_flex()
            .items_center()
            .gap(zoomed(8.0))
            .px(zoomed(8.0))
            .py(zoomed(3.0))
            .child(preview)
            .child(
                div().flex_1().min_w_0().child(
                    TextField::new("accent-hex", &self.input)
                        .size(FieldSize::Small)
                        .invalid(self.refused)
                        .trailing(apply),
                ),
            )
    }
}
