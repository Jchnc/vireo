//! A switch, and a checkbox.

use gpui_kit::assets::IconName;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyledExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div, px,
};
use std::rc::Rc;

use super::frame::DISABLED_OPACITY;
use super::size::FieldSize;
use crate::focus::FocusRing as _;
use crate::zoom::zoomed;

type Changed = Rc<dyn Fn(&bool, &mut Window, &mut App) + 'static>;

/// An on/off switch with an optional label beside it.
///
/// ```ignore
/// SwitchField::new("word-wrap", self.wrap)
///     .label("Wrap long lines")
///     .on_change(cx.listener(|this, on: &bool, _, cx| this.set_wrap(*on, cx)))
/// ```
#[derive(IntoElement)]
pub struct SwitchField {
    id: ElementId,
    checked: bool,
    label: Option<SharedString>,
    name: Option<SharedString>,
    size: FieldSize,
    disabled: bool,
    on_change: Option<Changed>,
    style: StyleRefinement,
}

impl SwitchField {
    /// A switch of the medium size.
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: None,
            name: None,
            size: FieldSize::default(),
            disabled: false,
            on_change: None,
            style: StyleRefinement::default(),
        }
    }

    /// The text beside the switch, which also names it to screen readers.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// What screen readers announce when there is no visible label.
    #[must_use]
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The size of the track and of the label.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Fades the switch and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` with the new state when the switch is flipped.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Styled for SwitchField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for SwitchField {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let track = match self.size {
            FieldSize::Small => Size::XSmall,
            FieldSize::Medium => Size::Small,
            FieldSize::Large => Size::Medium,
        };
        let text = zoomed(self.size.text());
        let mut switch = Switch::new(self.id)
            .with_size(track)
            .checked(self.checked)
            .disabled(self.disabled);
        if let Some(name) = self.name {
            switch = switch.accessibility_label(name);
        }
        if let Some(label) = self.label {
            switch = switch.label(label).text_size(text);
        }
        if let Some(handler) = self.on_change {
            switch = switch.on_change(move |checked, window, cx| handler(checked, window, cx));
        }
        if !self.disabled {
            switch = switch.cursor_pointer();
        }
        switch.refine_style(&self.style)
    }
}

/// A checkbox with a label beside it.
///
/// ```ignore
/// CheckField::new("amend", self.amend)
///     .label("Amend the last commit")
///     .on_change(cx.listener(|this, on: &bool, window, cx| this.set_amend(*on, window, cx)))
/// ```
#[derive(IntoElement)]
pub struct CheckField {
    id: ElementId,
    checked: bool,
    label: SharedString,
    size: FieldSize,
    disabled: bool,
    on_change: Option<Changed>,
    style: StyleRefinement,
}

impl CheckField {
    /// A checkbox of the medium size.
    pub fn new(id: impl Into<ElementId>, checked: bool) -> Self {
        Self {
            id: id.into(),
            checked,
            label: SharedString::default(),
            size: FieldSize::default(),
            disabled: false,
            on_change: None,
            style: StyleRefinement::default(),
        }
    }

    /// The text beside the box; clicking it toggles the box too.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// The size of the box and of the label.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Fades the checkbox and ignores the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Runs `handler` with the new state when the box is toggled.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Styled for CheckField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// Space between the focus ring and what it surrounds.
const RING_ROOM: f32 = 4.0;

/// Side of the box.
fn box_side(size: FieldSize) -> f32 {
    match size {
        FieldSize::Small => 13.0,
        FieldSize::Medium => 14.0,
        FieldSize::Large => 16.0,
    }
}

impl RenderOnce for CheckField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (checked, disabled) = (self.checked, self.disabled);
        let primary = theme.primary;
        let (foreground, ring) = (theme.foreground, theme.ring);
        let (border, hover) = (theme.input, theme.muted_foreground.opacity(0.5));
        let group: SharedString = format!("check-{}", self.id).into();
        let side = box_side(self.size);
        let check = div()
            .flex_none()
            .size(zoomed(side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .border_1()
            .border_color(if checked { primary } else { border })
            .when(checked, |el| {
                el.bg(primary).child(
                    Icon::new(IconName::Check)
                        .with_size(zoomed(side - 3.0))
                        .text_color(theme.primary_foreground),
                )
            })
            .when(!checked && !disabled, |el| {
                el.group_hover(group.clone(), move |style| style.border_color(hover))
            });
        div()
            .id(self.id.clone())
            .group(group)
            .flex()
            .items_center()
            .gap(px(self.size.gap() + 2.0))
            // Room for the focus ring around the box and its label, taken
            // back by the margin so the checkbox sits where it did.
            .px(px(RING_ROOM))
            .mx(px(-RING_ROOM))
            .py(px(2.0))
            .rounded(px(4.0))
            .text_size(zoomed(self.size.text()))
            .text_color(theme.muted_foreground)
            .when(disabled, |el| el.opacity(DISABLED_OPACITY))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .focus_ring(ring)
                    .hover(move |style| style.text_color(foreground))
            })
            .child(check)
            .child(self.label)
            .when_some(self.on_change.filter(|_| !disabled), move |el, handler| {
                el.on_click(move |_, window, cx| handler(&!checked, window, cx))
            })
            .refine_style(&self.style)
    }
}
