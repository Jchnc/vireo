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
use crate::zoom::zoomed;

/// Height of the action: lower than a field, so a few of them fit a narrow view.
const HEIGHT: f32 = 22.0;

/// Size of its icon and the space between the icon and the label.
const ICON: f32 = 12.0;
const GAP: f32 = 5.0;

/// How much the action fades when it cannot be used.
const DISABLED_OPACITY: f32 = 0.45;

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
/// border or a fill at rest. It is an element: wrap it in a `div` with an id to give it a
/// menu that opens below it.
#[derive(IntoElement)]
pub struct LinkButton {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    disabled: bool,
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
        let (hover, active, ring) = (theme.list_hover, theme.list_active, theme.ring);
        let disabled = self.disabled;
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(zoomed(GAP))
            .h(zoomed(HEIGHT))
            .px(zoomed(FieldSize::Small.inset()))
            .rounded(theme.radius)
            .text_size(zoomed(FieldSize::Small.text()))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.primary)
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
            .child(self.label)
            .when_some(self.on_click.filter(|_| !disabled), |el, handler| {
                el.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}
