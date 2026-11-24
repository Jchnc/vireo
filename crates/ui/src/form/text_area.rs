//! A multi-line text field.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Sizable as _, Size, StyledExt as _};
use gpui_kit::{
    App, ElementId, Entity, IntoElement, ParentElement as _, RenderOnce, StyleRefinement, Styled,
    Window, div, px,
};

use super::frame::FieldFrame;
use super::size::FieldSize;
use crate::zoom::zoomed;

/// A multi-line text field in the shared frame.
///
/// How many lines it shows is the state's business: build it with
/// `TextareaState::auto_grow(min, max)` and the field grows with the text up
/// to `max` lines, then scrolls.
///
/// ```ignore
/// let message = cx.new(|cx| {
///     TextareaState::new(window, cx)
///         .placeholder("Message")
///         .auto_grow(2, 8)
/// });
/// TextArea::new("commit-message", &message)
/// ```
#[derive(IntoElement)]
pub struct TextArea {
    id: ElementId,
    state: Entity<TextareaState>,
    size: FieldSize,
    invalid: bool,
    disabled: bool,
    quiet: bool,
    style: StyleRefinement,
}

impl TextArea {
    /// A field of the medium size; `id` must be unique in the window.
    pub fn new(id: impl Into<ElementId>, state: &Entity<TextareaState>) -> Self {
        Self {
            id: id.into(),
            state: state.clone(),
            size: FieldSize::default(),
            invalid: false,
            disabled: false,
            quiet: false,
            style: StyleRefinement::default(),
        }
    }

    /// The text size and the least height of the field.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Turns the border red.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Blends the field with its surface: a soft tint without a border until it has the focus.
    #[must_use]
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    /// Fades the field and stops it taking input.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for TextArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for TextArea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let text = Textarea::new(&self.state)
            .with_size(Size::Small)
            .appearance(false)
            .disabled(self.disabled)
            .text_size(zoomed(self.size.text()));
        FieldFrame::new(self.id)
            .size(self.size)
            .invalid(self.invalid)
            .disabled(self.disabled)
            .quiet(self.quiet)
            .auto_height(true)
            .items_start()
            .refine_style(&self.style)
            .child(div().w_full().min_w_0().py(px(3.0)).child(text))
    }
}
