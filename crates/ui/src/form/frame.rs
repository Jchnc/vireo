//! The frame every field is drawn in.

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FocusHandle, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement, RenderOnce, StyleRefinement, Styled, Window, div,
};

use super::size::FieldSize;
use super::tone::{DISABLED_OPACITY, Tone};
use crate::focus::ring_shadow;
use crate::zoom::zoomed;

/// The colors a frame's border is chosen from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Palette {
    pub input: Hsla,
    pub hover: Hsla,
    pub ring: Hsla,
    pub danger: Hsla,
}

/// The border color of a frame in each state, and how faded it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Edges {
    pub rest: Hsla,
    pub hover: Hsla,
    pub focus: Hsla,
    pub opacity: f32,
}

impl Edges {
    /// An invalid frame keeps its error color whatever the pointer or focus
    /// do; a disabled one stops reacting to the pointer.
    pub(crate) fn resolve(palette: Palette, invalid: bool, disabled: bool) -> Self {
        let (rest, hover, focus) = if invalid {
            (palette.danger, palette.danger, palette.danger)
        } else {
            (palette.input, palette.hover, palette.ring)
        };
        Self {
            rest,
            hover: if disabled { rest } else { hover },
            focus,
            opacity: if disabled { DISABLED_OPACITY } else { 1.0 },
        }
    }
}

/// Whether a frame draws its border and background.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Chrome {
    #[default]
    Framed,
    /// A soft tint with no border until the pointer or the focus asks for one.
    Quiet,
    Bare,
}

/// Whether a frame keeps its height or grows with its content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Growth {
    #[default]
    Fixed,
    Grows,
}

/// The box that holds a field: one height, radius, border and focus ring
/// whatever the field inside is.
///
/// The ring shows while the frame or anything in it has the focus, so a
/// frame around a stepper or a dropdown rings like one around plain text.
/// Controls build on it; use it directly only for a new kind of field.
#[derive(IntoElement)]
pub struct FieldFrame {
    id: ElementId,
    size: FieldSize,
    invalid: bool,
    disabled: bool,
    chrome: Chrome,
    growth: Growth,
    focus_target: Option<FocusHandle>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl FieldFrame {
    /// A frame; `id` must be unique among the frames of a window.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            size: FieldSize::default(),
            invalid: false,
            disabled: false,
            chrome: Chrome::default(),
            growth: Growth::default(),
            focus_target: None,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    /// The height and text size of the frame.
    #[must_use]
    pub fn size(mut self, size: FieldSize) -> Self {
        self.size = size;
        self
    }

    /// Draws the border in the error color.
    #[must_use]
    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Fades the frame and stops it reacting to the pointer.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Leaves out the border and background, for a field that sits on a
    /// surface of its own such as a palette.
    #[must_use]
    pub fn bare(mut self, bare: bool) -> Self {
        self.chrome = if bare { Chrome::Bare } else { Chrome::Framed };
        self
    }

    /// Draws the frame as a soft tint that blends with the surface it sits on, bordered only
    /// while it has the focus, for a field in a dense panel that should not read as a box.
    #[must_use]
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.chrome = if quiet { Chrome::Quiet } else { Chrome::Framed };
        self
    }

    /// Lets the frame grow with its content, from its height at least.
    #[must_use]
    pub fn auto_height(mut self, auto_height: bool) -> Self {
        self.growth = if auto_height {
            Growth::Grows
        } else {
            Growth::Fixed
        };
        self
    }

    /// Sends the focus to `target` when the pointer presses anywhere in the
    /// frame, such as on its padding, so a click always lands in the field.
    /// Without it the frame takes the focus itself.
    #[must_use]
    pub fn focus_on_press(mut self, target: FocusHandle) -> Self {
        self.focus_target = Some(target);
        self
    }
}

impl Styled for FieldFrame {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for FieldFrame {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FieldFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Keyed by the frame, so the handle outlives the frame element and
        // callers need not own one.
        let focus = window
            .use_keyed_state((self.id.clone(), "focus"), cx, |_, cx| {
                cx.focus_handle().tab_stop(false)
            })
            .read(cx)
            .clone();
        // Not `in_focus`: that also holds while a view around the frame has the
        // focus, which would ring every field of a page at once.
        let focused = focus.contains_focused(window, cx);
        let theme = cx.theme();
        let tone = Tone::of(theme);
        let edges = Edges::resolve(
            Palette {
                input: tone.edge,
                hover: tone.edge_hover(),
                ring: tone.ring,
                danger: tone.danger,
            },
            self.invalid,
            self.disabled,
        );
        let height = zoomed(self.size.height());
        let (chrome, grows) = (self.chrome, self.growth == Growth::Grows);
        let (tint, tint_hover) = (tone.quiet_fill(), tone.hover);
        // The ring of the focus: the edge in the ring color and a soft band inside it. An invalid
        // field rings in its error color.
        let band = ring_shadow(edges.focus, crate::zoom::factor());
        let disabled = self.disabled;
        div()
            .id(self.id)
            .track_focus(&focus)
            .flex()
            .items_center()
            .w_full()
            .min_w_0()
            .when(grows, |el| el.min_h(height))
            .when(!grows, |el| el.h(height))
            .text_size(zoomed(self.size.text()))
            .text_color(theme.foreground)
            .when(chrome == Chrome::Framed, |el| {
                el.rounded(theme.radius)
                    .border_1()
                    .border_color(edges.rest)
                    .bg(tone.surface)
                    .when(!disabled, |el| {
                        el.hover(move |style| style.border_color(edges.hover))
                    })
                    .when(focused, |el| {
                        el.border_color(edges.focus).shadow(band.clone())
                    })
            })
            .when(chrome == Chrome::Quiet, |el| {
                el.rounded(theme.radius)
                    .border_1()
                    .border_color(Hsla::transparent_black())
                    .bg(tint)
                    .when(!disabled, |el| el.hover(move |style| style.bg(tint_hover)))
                    // With the focus the tint gives way to the surface, as a field that is
                    // being typed in reads as open.
                    .when(focused, |el| {
                        el.border_color(edges.focus)
                            .bg(tone.surface)
                            .shadow(band.clone())
                    })
            })
            .when(disabled, |el| el.opacity(edges.opacity))
            .when_some(self.focus_target.filter(|_| !disabled), |el, target| {
                el.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    window.focus(&target, cx);
                    // The frame would otherwise take the focus for itself.
                    window.prevent_default();
                })
            })
            .refine_style(&self.style)
            .children(self.children)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn palette() -> Palette {
        Palette {
            input: hsla(0.0, 0.0, 0.3, 1.0),
            hover: hsla(0.0, 0.0, 0.5, 1.0),
            ring: hsla(0.6, 0.8, 0.5, 1.0),
            danger: hsla(0.0, 0.9, 0.5, 1.0),
        }
    }

    #[test]
    fn a_plain_frame_lightens_on_hover_and_rings_on_focus() {
        let colors = palette();
        let edges = Edges::resolve(colors, false, false);
        assert_eq!(edges.rest, colors.input);
        assert_eq!(edges.hover, colors.hover);
        assert_eq!(edges.focus, colors.ring);
        assert!((edges.opacity - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn an_invalid_frame_keeps_the_error_color_in_every_state() {
        let colors = palette();
        let edges = Edges::resolve(colors, true, false);
        assert_eq!(edges.rest, colors.danger);
        assert_eq!(edges.hover, colors.danger);
        assert_eq!(edges.focus, colors.danger);
    }

    #[test]
    fn a_disabled_frame_fades_and_ignores_the_pointer() {
        let colors = palette();
        let edges = Edges::resolve(colors, false, true);
        assert_eq!(edges.hover, edges.rest);
        assert!((edges.opacity - DISABLED_OPACITY).abs() < f32::EPSILON);
    }
}
