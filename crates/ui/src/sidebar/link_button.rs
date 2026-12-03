//! A quiet text action.

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div,
};

use crate::focus::FocusRing as _;
use crate::form::FieldSize;
use crate::form::tone::DISABLED_OPACITY;
use crate::zoom::zoomed;

/// Height of the action: lower than a field, so a few of them fit a narrow view.
const HEIGHT: f32 = 22.0;

/// Height of a tinted action, which stands in a row of fields and buttons and is as tall as
/// they are.
const TINTED_HEIGHT: f32 = 24.0;

/// How much of its color a tinted action is filled with at rest, under the pointer and pressed.
const TINT: [f32; 3] = [0.14, 0.22, 0.30];

/// Size of its icon and the space between the icon and the label.
const ICON: f32 = 12.0;
const GAP: f32 = 5.0;

type Handler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A text action in the accent color without a box around it: the one thing to do in a view
/// that has nothing in it yet, such as "New request".
///
/// ```ignore
/// LinkButton::new("requests-new", "New request")
///     .icon(IconName::Plus)
///     .on_click(cx.listener(|_, _, _, cx| cx.emit(PanelEvent::New)))
/// ```
///
/// It tints under the pointer like a row does, so it reads as pressable without drawing a
/// border or a fill at rest. In a toolbar the one thing to do is [`tinted`](Self::tinted): a
/// soft fill of its color at rest, which is a compact primary action instead of a button as
/// loud as a full one. It is an element: wrap it in a `div` with an id to give it a menu that
/// opens below it.
#[derive(IntoElement)]
pub struct LinkButton {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    disabled: bool,
    tinted: bool,
    danger: bool,
    on_click: Option<Handler>,
}

impl LinkButton {
    /// An action named `label`; `id` must be unique among the elements of a window.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            disabled: false,
            tinted: false,
            danger: false,
            on_click: None,
        }
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Fades the action and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Fills the action softly with its color at rest, for the primary action of a toolbar.
    #[must_use]
    pub fn tinted(mut self) -> Self {
        self.tinted = true;
        self
    }

    /// Draws the action in the error color, for one that stops or destroys something.
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Runs `handler` on a click, or on Enter or Space while focused.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for LinkButton {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tone = if self.danger {
            theme.danger
        } else {
            theme.primary
        };
        let (hover, active, ring) = if self.tinted {
            (tone.opacity(TINT[1]), tone.opacity(TINT[2]), theme.ring)
        } else {
            (theme.list_hover, theme.list_active, theme.ring)
        };
        let (tinted, disabled) = (self.tinted, self.disabled);
        div()
            .id(self.id)
            .flex()
            .flex_shrink_1()
            .min_w_0()
            .max_w_full()
            .items_center()
            .gap(zoomed(GAP))
            .h(zoomed(if tinted { TINTED_HEIGHT } else { HEIGHT }))
            .px(zoomed(
                FieldSize::Small.inset() + if tinted { 2.0 } else { 0.0 },
            ))
            .when(tinted, |el| el.bg(tone.opacity(TINT[0])))
            .rounded(theme.radius)
            .text_size(zoomed(FieldSize::Small.text()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(tone)
            .whitespace_nowrap()
            .when(disabled, |el| el.opacity(DISABLED_OPACITY))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(active))
                    .tab_index(0)
                    .focus_ring(ring)
            })
            .when_some(self.icon, |el, icon| {
                el.child(icon.with_size(zoomed(ICON)).flex_none())
            })
            // In a view too narrow for the label it ends in an ellipsis, not past the view.
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(self.label),
            )
            .when_some(self.on_click.filter(|_| !disabled), |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_is_quiet_until_it_is_tinted() {
        let action = LinkButton::new("a", "Run");
        assert!(!action.tinted && !action.danger);
        let action = action.tinted().danger();
        assert!(action.tinted && action.danger);
    }

    #[test]
    fn the_tint_deepens_from_rest_to_pressed() {
        const { assert!(TINT[0] < TINT[1] && TINT[1] < TINT[2]) };
        const { assert!(TINTED_HEIGHT > HEIGHT) };
    }
}
