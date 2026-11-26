//! A one-line text field.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, Entity, Focusable as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, StyleRefinement, Styled, TextAlign, Window, div, px,
};

use super::frame::{Chrome, FieldFrame};
use super::size::FieldSize;
use crate::zoom::zoomed;

/// A one-line text field in the shared frame.
///
/// The text itself lives in the caller's [`InputState`], so the caller keeps
/// reading it, subscribing to its events and focusing it as before. The field
/// adds the frame, an optional icon before the text and a slot after it for
/// buttons.
///
/// ```ignore
/// TextField::new("branch-name", &self.name)
///     .size(FieldSize::Small)
///     .error(self.problem.clone())
/// ```
#[derive(IntoElement)]
pub struct TextField {
    id: ElementId,
    input: Entity<InputState>,
    size: FieldSize,
    leading: Option<Icon>,
    trailing: Vec<AnyElement>,
    error: Option<SharedString>,
    invalid: bool,
    disabled: bool,
    chrome: Chrome,
    text_size: Option<Pixels>,
    align_end: bool,
    style: StyleRefinement,
}

impl TextField {
    /// A field of the medium size; `id` must be unique in the window.
    pub fn new(id: impl Into<ElementId>, input: &Entity<InputState>) -> Self {
        Self {
            id: id.into(),
            input: input.clone(),
            size: FieldSize::default(),
            leading: None,
            trailing: Vec::new(),
            error: None,
            invalid: false,
            disabled: false,
            chrome: Chrome::default(),
            text_size: None,
            align_end: false,
            style: StyleRefinement::default(),
        }
    }

    /// The height, text size and spacing of the field.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// An icon before the text.
    #[must_use]
    pub fn leading(mut self, icon: impl Into<Icon>) -> Self {
        self.leading = Some(icon.into());
        self
    }

    /// Adds an element after the text, such as an
    /// [`IconButton`](super::IconButton) fitted with
    /// [`inside`](super::IconButton::inside).
    #[must_use]
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }

    /// Why the text is not accepted: the border turns red and the message
    /// shows under the field.
    #[must_use]
    pub fn error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.error = error.map(Into::into);
        self
    }

    /// Turns the border red without a message, for callers that show the
    /// problem elsewhere.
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

    /// Leaves out the border and background, for a field on a surface of its
    /// own such as a palette.
    #[must_use]
    pub fn bare(mut self, bare: bool) -> Self {
        self.chrome = if bare { Chrome::Bare } else { Chrome::Framed };
        self
    }

    /// Draws the field as a soft tint with no border until the pointer or the focus asks for
    /// one, for a field that sits in a bar and should not read as a box.
    #[must_use]
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.chrome = if quiet { Chrome::Quiet } else { Chrome::Framed };
        self
    }

    /// Sets the text size when the size's own does not fit.
    #[must_use]
    pub fn text_size(mut self, size: impl Into<Pixels>) -> Self {
        self.text_size = Some(size.into());
        self
    }

    /// Aligns the text to the end, as numbers are.
    #[must_use]
    pub fn align_end(mut self, align_end: bool) -> Self {
        self.align_end = align_end;
        self
    }
}

impl Styled for TextField {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// The input drawn without a frame of its own, filling what holds it.
pub(super) fn bare_input(
    input: &Entity<InputState>,
    size: FieldSize,
    text_size: Option<Pixels>,
    disabled: bool,
) -> Input {
    let input = Input::new(input)
        .with_size(Size::Small)
        .appearance(false)
        .disabled(disabled);
    // The frame pads and aligns, so the input only has to fill its slot.
    input
        .px(px(0.0))
        .py(px(0.0))
        .size_full()
        .text_size(text_size.unwrap_or(zoomed(size.text())))
}

impl RenderOnce for TextField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.size;
        let (inset, gap) = (zoomed(size.inset()), zoomed(size.gap()));
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        let handle = self.input.focus_handle(cx);
        let has_leading = self.leading.is_some();
        let has_trailing = !self.trailing.is_empty();
        let message = self.error;
        let wrap = message.is_some();

        let mut input = bare_input(&self.input, size, self.text_size, self.disabled);
        if self.align_end {
            input = input.text_align(TextAlign::Right);
        }
        let mut frame = FieldFrame::new(self.id)
            .size(size)
            .invalid(self.invalid || wrap)
            .disabled(self.disabled)
            .bare(self.chrome == Chrome::Bare)
            .when(self.chrome == Chrome::Quiet, |frame| frame.quiet(true))
            .focus_on_press(handle);
        if !wrap {
            frame = frame.refine_style(&self.style);
        }
        let frame = frame
            .children(self.leading.map(|icon| {
                div()
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .pl(inset)
                    .text_color(muted)
                    .child(icon.with_size(zoomed(size.icon())))
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(if has_leading { gap } else { inset })
                    .pr(if has_trailing { gap } else { inset })
                    .child(input),
            )
            .when(has_trailing, |el| {
                el.child(
                    h_flex()
                        .flex_none()
                        .items_center()
                        .gap_0p5()
                        .pr(zoomed(2.0))
                        .children(self.trailing),
                )
            });
        match message {
            Some(message) => v_flex()
                .gap_1()
                .w_full()
                .refine_style(&self.style)
                .child(frame)
                .child(
                    div()
                        .text_size(zoomed(12.0))
                        .line_height(zoomed(16.0))
                        .text_color(danger)
                        .child(message),
                )
                .into_any_element(),
            None => frame.into_any_element(),
        }
    }
}
