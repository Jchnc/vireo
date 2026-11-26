//! A line of text on a canvas with references in it: the words as they are, and each reference
//! as the small label a chip is, between them.
//!
//! The canvas paints text itself, a line at a time, so the line is cut at its references and
//! laid out here: [`lay_out`] says where each piece goes, [`paint`] draws them and
//! [`chip_at`] tells which reference a point of the canvas is on.

use std::ops::Range;

use vireo_scratchpad::{FileRef, Piece, pieces};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Font, Hsla, Pixels, Point, ShapedLine, TextAlign, TextRun, TransformationMatrix, Window,
    fill, font, point, px, size,
};

use crate::file_icons;

/// How much of the font size the room around the label of a chip is, at each side.
const PAD: f32 = 0.28;
/// How much of the font size the icon of a chip is.
const ICON: f32 = 0.95;
/// How big the label of a chip is, as part of the size of the words.
const LABEL: f32 = 0.9;
/// How tall a chip is as part of the height of a line.
const HEIGHT: f32 = 0.86;

/// One piece of a laid out line.
pub(crate) enum Part {
    /// Words, shaped.
    Words { x: f32, line: ShapedLine },
    /// A chip: where it starts and how wide it is, what it points at and where its link is in
    /// the line, in bytes.
    Chip {
        x: f32,
        width: f32,
        label: ShapedLine,
        reference: FileRef,
        words: Range<usize>,
    },
}

/// A line of text laid out, from its left edge.
pub(crate) struct Laid {
    pub parts: Vec<Part>,
}

impl Laid {
    /// How far the line reaches from its left edge, which a line that is centered is centered by.
    pub(crate) fn width(&self) -> f32 {
        self.parts.last().map_or(0.0, |part| match part {
            Part::Words { x, line } => x + line.width.as_f32(),
            Part::Chip { x, width, .. } => x + width,
        })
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
pub(crate) fn lay_out(
    window: &Window,
    cx: &App,
    text: &str,
    font_size: Pixels,
    color: Hsla,
) -> Laid {
    let face = font(cx.theme().font_family.clone());
    let shape = |text: &str, size: Pixels| {
        window.text_system().shape_line(
            text.to_owned().into(),
            size,
            &[run(text.len(), &face, color)],
            None,
        )
    };
    let side = font_size.as_f32() * PAD;
    let mut x = 0.0;
    let mut parts = Vec::new();
    for piece in pieces(text) {
        match piece {
            Piece::Words("") => {}
            Piece::Words(words) => {
                let line = shape(words, font_size);
                let width = line.width.as_f32();
                parts.push(Part::Words { x, line });
                x += width;
            }
            Piece::Place(found) => {
                let label = shape(&found.reference.label(), font_size * LABEL);
                let width = side * 3.0 + font_size.as_f32() * ICON + label.width.as_f32();
                parts.push(Part::Chip {
                    x,
                    width,
                    label,
                    reference: found.reference,
                    words: found.range,
                });
                x += width + side;
            }
        }
    }
    Laid { parts }
}

/// Paints the laid out line with its top left corner at `origin`, in lines `line_height` tall.
pub(crate) fn paint(
    window: &mut Window,
    cx: &mut App,
    laid: &Laid,
    origin: Point<Pixels>,
    (font_size, line_height): (Pixels, Pixels),
) {
    let theme = cx.theme().clone();
    for part in &laid.parts {
        match part {
            Part::Words { x, line } => {
                let _ = line.paint(
                    point(origin.x + px(*x), origin.y),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            Part::Chip {
                x,
                width,
                label,
                reference,
                ..
            } => {
                let height = line_height * HEIGHT;
                let top = origin.y + (line_height - height) / 2.0;
                let left = origin.x + px(*x);
                window.paint_quad(
                    fill(
                        vireo_ui::gpui::Bounds::new(point(left, top), size(px(*width), height)),
                        theme.muted_foreground.opacity(0.18),
                    )
                    .corner_radii(px(font_size.as_f32() * 0.3)),
                );
                let side = font_size.as_f32() * PAD;
                let icon = file_icons::of_name(reference.name(), IconName::File, cx);
                let tint = icon.color(cx).unwrap_or(theme.muted_foreground);
                let glyph = px(font_size.as_f32() * ICON);
                let _ = window.paint_svg(
                    vireo_ui::gpui::Bounds::new(
                        point(left + px(side), top + (height - glyph) / 2.0),
                        size(glyph, glyph),
                    ),
                    icon.path().to_owned().into(),
                    None,
                    TransformationMatrix::unit(),
                    tint,
                    cx,
                );
                let _ = label.paint(
                    point(
                        left + px(side * 2.0 + font_size.as_f32() * ICON),
                        origin.y + (line_height - font_size * LABEL * 1.3) / 2.0,
                    ),
                    font_size * LABEL * 1.3,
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
pub(crate) fn chip_at(laid: &Laid, across: f32) -> Option<(FileRef, Range<usize>)> {
    laid.parts.iter().find_map(|part| match part {
        Part::Chip {
            x,
            width,
            reference,
            words,
            ..
        } if (*x..*x + *width).contains(&across) => Some((reference.clone(), words.clone())),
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
    fn two_chips() -> Laid {
        let chip = |x: f32, path: &str| Part::Chip {
            x,
            width: 50.0,
            label: ShapedLine::default(),
            reference: place(path),
            words: 0..0,
        };
        Laid {
            parts: vec![
                Part::Words {
                    x: 0.0,
                    line: ShapedLine::default(),
                },
                chip(10.0, "a.rs"),
                chip(70.0, "b.rs"),
            ],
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

    #[test]
    fn a_line_reaches_as_far_as_its_last_piece() {
        assert!((two_chips().width() - 120.0).abs() < 1e-3);
        assert!(Laid { parts: Vec::new() }.width().abs() < 1e-3);
    }
}
