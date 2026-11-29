//! Learning where an element is drawn.
//!
//! A menu opens beside its trigger and a tip beside its own, so both need the trigger's bounds as
//! they are drawn. An invisible layer laid over the trigger reports them; [`cover`] makes sure the
//! layer lies exactly over it. An absolutely positioned child without insets sits where it would
//! have stood in the flow, which in a block is under the content that came before it, so a layer
//! that was only given a size reported bounds shifted down by the height of the button it was
//! meant to measure.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, FontWeight, Hsla, IntoElement, SharedString, TextRun, font};
use gpui_kit::{Bounds, Pixels, Styled, Window, canvas};

/// Stretches `layer` over its parent, whatever the parent's layout is.
pub(crate) fn cover<S: Styled>(layer: S) -> S {
    layer.absolute().top_0().left_0().size_full()
}

/// An invisible layer that hands the bounds its parent is drawn at to `record`, each frame.
pub(crate) fn probe(
    record: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    cover(canvas(
        move |bounds, window, cx| record(bounds, window, cx),
        |_, (), _, _| {},
    ))
}

/// How wide `text` is when drawn in `weight` at `size` in the font of the theme, in pixels of
/// the window, for what has to fit before it is drawn. A line break counts as a space.
pub fn text_width(text: &str, size: Pixels, weight: FontWeight, window: &Window, cx: &App) -> f32 {
    let text: SharedString = text.replace(['\n', '\r'], " ").into();
    let run = TextRun {
        len: text.len(),
        font: gpui_kit::Font {
            weight,
            ..font(cx.theme().font_family.clone())
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, size, &[run], None)
        .width
        .as_f32()
}
