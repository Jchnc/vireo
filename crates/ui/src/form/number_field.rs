//! A field for a number.

use gpui_kit::assets::IconName;
use gpui_kit::base::{Button, NumberInput};
use gpui_kit::component::input::InputState;
use gpui_kit::component::{ActiveTheme as _, Icon, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ElementId, Entity, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StyleRefinement, Styled, TextAlign, Window,
};

use super::frame::FieldFrame;
use super::size::FieldSize;
use super::text_field::bare_input;
use crate::zoom::zoomed;

/// Space between a stepper tile and the frame around it.
const STEP_MARGIN: f32 = 2.0;

/// Corner radius of a stepper tile.
const STEP_RADIUS: f32 = 3.0;

/// A field for a number: the value at the end, with small steppers in the
/// frame. The arrow keys step it too; the caller subscribes to the state's
/// `NumberInputEvent::Step` to apply the step.
///
/// ```ignore
/// NumberField::new("tab-size", "Tab size", &self.tab_size)
/// ```
#[derive(IntoElement)]
pub struct NumberField {
    id: ElementId,
    input: Entity<InputState>,
    label: SharedString,
    size: FieldSize,
    invalid: bool,
    disabled: bool,
    style: StyleRefinement,
}

impl NumberField {
    /// A field of the medium size. `label` is what screen readers announce.
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        input: &Entity<InputState>,
    ) -> Self {
        Self {
            id: id.into(),
            input: input.clone(),
            label: label.into(),
            size: FieldSize::default(),
            invalid: false,
            disabled: false,
            style: StyleRefinement::default(),
        }
    }

    /// The height, text size and stepper width of the field.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Turns the border red, as when the text is not a number in range.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Fades the field and stops it taking input.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for NumberField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for NumberField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, foreground) = (theme.muted_foreground, theme.foreground);
        let hover = theme.list_hover;
        let size = self.size;
        let (width, glyph, room) = (
            zoomed(size.stepper()),
            zoomed(if size == FieldSize::Small { 12.0 } else { 14.0 }),
            zoomed(STEP_MARGIN),
        );
        // Two quiet halves with no rules between them: the chevrons light up a tile of their
        // own under the pointer, inset from the frame like the buttons of the other fields.
        let step = move |button: Button, icon: IconName, top: bool| {
            button
                .w(width)
                .flex()
                .items_center()
                .justify_center()
                .mr(room)
                .when(top, |el| el.mt(room))
                .when(!top, |el| el.mb(room))
                .rounded(zoomed(STEP_RADIUS))
                .text_color(muted)
                .when(!self.disabled, |el| {
                    el.hover(move |style| style.bg(hover).text_color(foreground))
                })
                .child(Icon::new(icon).size(glyph))
        };
        let input = bare_input(&self.input, size, None, self.disabled)
            .px(zoomed(size.inset()))
            .text_align(TextAlign::Right);
        let stepper = NumberInput::new(&self.input)
            .disabled(self.disabled)
            .accessibility_label(self.label)
            .controls_right()
            .size_full()
            .input(input)
            .increment_button(move |button| step(button, IconName::ChevronUp, true))
            .decrement_button(move |button| step(button, IconName::ChevronDown, false));
        FieldFrame::new(self.id)
            .size(size)
            .invalid(self.invalid)
            .disabled(self.disabled)
            .refine_style(&self.style)
            .child(stepper)
    }
}
