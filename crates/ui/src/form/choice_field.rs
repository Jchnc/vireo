//! A field that shows what is chosen and asks for another choice when pressed.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, ElementId, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window,
    div,
};

use super::frame::FieldFrame;
use super::size::FieldSize;
use super::tone::Tone;
use crate::tip::{self, Tip};
use crate::zoom::zoomed;

/// The side of the icons that frame the text, a step under the text.
const ICON_STEP: f32 = 2.0;

/// What a press on a choice field does.
type Handler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A field in the shared frame that shows the current choice, with an icon before it and a
/// chevron after, and leaves picking another to the caller: a press, or Enter or Space with
/// the keyboard focus on it, runs the handler, which typically opens a menu or a picker.
///
/// [`SelectField`](super::SelectField) is the same look for a list the field owns; use this one
/// where the choices are made elsewhere.
///
/// ```ignore
/// ChoiceField::new("config", self.config.clone())
///     .icon(IconName::Bug)
///     .placeholder("No configuration")
///     .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::PickConfig)))
/// ```
#[derive(IntoElement)]
pub struct ChoiceField {
    id: ElementId,
    value: Option<SharedString>,
    placeholder: SharedString,
    icon: Option<IconName>,
    size: FieldSize,
    disabled: bool,
    tooltip: Option<Tip>,
    on_click: Option<Handler>,
    style: StyleRefinement,
}

impl ChoiceField {
    /// A field of the small size, as the fields of a toolbar are, showing `value`, or its
    /// placeholder when there is none.
    pub fn new(id: impl Into<ElementId>, value: Option<impl Into<SharedString>>) -> Self {
        Self {
            id: id.into(),
            value: value.map(Into::into),
            placeholder: SharedString::default(),
            icon: None,
            size: FieldSize::Small,
            disabled: false,
            tooltip: None,
            on_click: None,
            style: StyleRefinement::default(),
        }
    }

    /// What shows, muted, while nothing is chosen.
    #[must_use]
    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Draws `icon` before the text.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The height and text size of the field.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Fades the field and stops it reacting.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows `tip` when the pointer rests on the field.
    #[must_use]
    pub fn tooltip(mut self, tip: impl Into<Tip>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    /// Runs `handler` when the field is pressed, or activated from the keyboard.
    #[must_use]
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl Styled for ChoiceField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for ChoiceField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tone = Tone::of(cx.theme());
        let size = self.size;
        let icon_size = zoomed(size.icon() - ICON_STEP);
        let chosen = self.value.is_some();
        let inner_id = ElementId::NamedChild(Arc::new(self.id.clone()), "press".into());
        let inner = div()
            .id(inner_id.clone())
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(zoomed(size.gap() + 2.0))
            .px(zoomed(size.inset()))
            .when(!self.disabled, |el| el.cursor_pointer().tab_index(0))
            .children(
                self.icon
                    .map(|icon| Icon::new(icon).with_size(icon_size).text_color(tone.muted)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if chosen { tone.text } else { tone.muted })
                    .child(self.value.unwrap_or(self.placeholder)),
            )
            .child(
                Icon::new(IconName::ChevronsUpDown)
                    .with_size(icon_size)
                    .text_color(tone.muted),
            );
        let inner = match self.tooltip {
            Some(tip) => tip::attach(inner, &inner_id, tip, window, cx),
            None => inner,
        };
        FieldFrame::new(self.id)
            .size(size)
            .quiet(true)
            .disabled(self.disabled)
            .flex_1()
            .refine_style(&self.style)
            .child(
                inner.when_some(self.on_click.filter(|_| !self.disabled), |el, handler| {
                    el.on_click(move |event, window, cx| handler(event, window, cx))
                }),
            )
    }
}
