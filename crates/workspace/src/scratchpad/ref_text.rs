//! A line of text on a canvas with references in it: the words as they are, and each reference
//! as the small label a chip is, between them.
//!
//! The canvas paints text itself, a line at a time, so the line is cut at its references and
//! laid out here: [`lay_out`] says where each piece goes, [`paint`] draws them and
//! [`chip_at`] tells which reference a point of the canvas is on. Where the pieces go is worked
//! out by `vireo_scratchpad::lay_line`, which the outlines of turned text are laid out by too.

use std::ops::Range;

use vireo_scratchpad::{
    CHIP_ALPHA, CHIP_LABEL, CHIP_LABEL_LINE, CHIP_ROUND, ChipBox, FileRef, Placed, lay_line,
};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Font, Hsla, Pixels, Point, ShapedLine, TextAlign, TextRun, TransformationMatrix, Window,
    fill, font, point, px, size,
};

use crate::file_icons;

/// A line of text laid out, from its left edge.
pub(crate) struct Laid<'a> {
    /// The words and chips, in order, each with the line it was shaped as.
    pub parts: Vec<Placed<'a, ShapedLine>>,
    /// How far the line reaches from its left edge.
    reach: f32,
}

impl Laid<'_> {
    /// How far the line reaches from its left edge, which a line that is centered is centered by.
    pub(crate) fn width(&self) -> f32 {
        self.reach
    }
}

/// The run of `len` bytes of text in `font` and `color`.
fn run(len: usize, font: &Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// Lays `text` out at `font_size` pixels: the words in `color`, the chips with their labels in
/// the same.
pub(crate) fn lay_out<'a>(
    window: &Window,
    cx: &App,
    text: &'a str,
    font_size: Pixels,
    color: Hsla,
) -> Laid<'a> {
    let face = font(cx.theme().font_family.clone());
    let (parts, reach) = lay_line(text, font_size.as_f32(), |words, size| {
        let line = window.text_system().shape_line(
            words.to_owned().into(),
            px(size),
            &[run(words.len(), &face, color)],
            None,
        );
        let width = line.width.as_f32();
        (line, width)
    });
    Laid { parts, reach }
}

/// Paints the laid out line with its top left corner at `origin`, in lines `line_height` tall.
pub(crate) fn paint(
    window: &mut Window,
    cx: &mut App,
    laid: &Laid<'_>,
    origin: Point<Pixels>,
    (font_size, line_height): (Pixels, Pixels),
) {
    let theme = cx.theme().clone();
    for part in &laid.parts {
        match part {
            Placed::Words { x, shaped, .. } => {
                let _ = shaped.paint(
                    point(origin.x + px(*x), origin.y),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            Placed::Chip {
                x,
                width,
                shaped,
                reference,
                ..
            } => {
                let parts = ChipBox::new(*x, *width, font_size.as_f32(), line_height.as_f32());
                let at =
                    |[across, down]: [f32; 2]| point(origin.x + px(across), origin.y + px(down));
                let (corner, extent) = parts.pill;
                window.paint_quad(
                    fill(
                        vireo_ui::gpui::Bounds::new(at(corner), size(px(extent[0]), px(extent[1]))),
                        theme.muted_foreground.opacity(CHIP_ALPHA),
                    )
                    .corner_radii(font_size * CHIP_ROUND),
                );
                let icon = file_icons::of_name(reference.name(), IconName::File, cx);
                let tint = icon.color(cx).unwrap_or(theme.muted_foreground);
                let (corner, side) = parts.icon;
                let _ = window.paint_svg(
                    vireo_ui::gpui::Bounds::new(at(corner), size(px(side), px(side))),
                    icon.path().to_owned().into(),
                    None,
                    TransformationMatrix::unit(),
                    tint,
                    cx,
                );
                let label_size = font_size * CHIP_LABEL * CHIP_LABEL_LINE;
                let _ = shaped.paint(
                    at(parts.label),
                    label_size,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }
}

/// The reference whose chip is under `at`, a distance `across` from the left edge of the line,
/// when one is, and where its link is in the line, in bytes.
pub(crate) fn chip_at(laid: &Laid<'_>, across: f32) -> Option<(FileRef, Range<usize>)> {
    laid.parts.iter().find_map(|part| match part {
        Placed::Chip {
            x,
            width,
            reference,
            link,
            ..
        } if (*x..*x + *width).contains(&across) => Some((reference.clone(), link.clone())),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(path: &str) -> FileRef {
        FileRef::new(None, path, Some(3), "")
    }

    /// A line of two chips, the first from 10 to 60 and the second from 70 to 120.
    fn two_chips() -> Laid<'static> {
        let chip = |x: f32, path: &str| Placed::Chip {
            x,
            width: 50.0,
            label: String::new(),
            shaped: ShapedLine::default(),
            reference: place(path),
            link: 0..0,
        };
        Laid {
            parts: vec![
                Placed::Words {
                    x: 0.0,
                    width: 0.0,
                    text: "",
                    shaped: ShapedLine::default(),
                },
                chip(10.0, "a.rs"),
                chip(70.0, "b.rs"),
            ],
            reach: 120.0,
        }
    }

    #[test]
    fn a_point_on_a_chip_is_on_its_reference() {
        let laid = two_chips();
        let at = |across| chip_at(&laid, across).map(|(reference, _)| reference);
        assert_eq!(at(10.0), Some(place("a.rs")));
        assert_eq!(at(59.9), Some(place("a.rs")));
        assert_eq!(at(100.0), Some(place("b.rs")));
    }

    #[test]
    fn a_point_beside_the_chips_is_on_none() {
        let laid = two_chips();
        assert_eq!(chip_at(&laid, 5.0), None);
        assert_eq!(chip_at(&laid, 65.0), None, "between the two");
        assert_eq!(chip_at(&laid, 120.0), None, "the edge past the last");
        assert_eq!(chip_at(&laid, -1.0), None);
    }
}
