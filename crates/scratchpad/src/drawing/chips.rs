//! How a line of text with references in it is laid out: the words as they are, and each
//! reference as the chip that shows its label, between them. The window that paints a line, the
//! outlines that draw it turned and the picture that is exported all lay it out from here, so the
//! chips are the same wherever they are drawn.

use std::ops::Range;

use crate::{FileRef, Piece, pieces};

/// How much of the size of the letters the room around the label of a chip is, at each side.
pub const CHIP_PAD: f32 = 0.28;
/// How much of the size of the letters the icon of a chip is.
pub const CHIP_ICON: f32 = 0.95;
/// How big the label of a chip is, as part of the size of the words.
pub const CHIP_LABEL: f32 = 0.9;
/// How tall a chip is as part of the height of a line.
pub const CHIP_HEIGHT: f32 = 0.86;
/// How round the corners of a chip are, as part of the size of the letters.
pub const CHIP_ROUND: f32 = 0.3;
/// How opaque the pill behind a chip is, in the gray of the muted words.
pub const CHIP_ALPHA: f32 = 0.18;
/// How tall the line of a chip's label is, as part of the size of that label.
pub const CHIP_LABEL_LINE: f32 = 1.3;

/// One piece of a line that is laid out, with what the caller measured of it.
#[derive(Clone, Debug, PartialEq)]
pub enum Placed<'a, T> {
    /// Words, from `x`.
    Words {
        /// Where they start, from the left edge of the line.
        x: f32,
        /// How wide they are.
        width: f32,
        /// What they say.
        text: &'a str,
        /// What was measured of them.
        shaped: T,
    },
    /// A chip, from `x`.
    Chip {
        /// Where it starts, from the left edge of the line.
        x: f32,
        /// How wide it is.
        width: f32,
        /// The words it shows.
        label: String,
        /// What was measured of the label.
        shaped: T,
        /// What it points at.
        reference: FileRef,
        /// Where its link is in the line, in bytes.
        link: Range<usize>,
    },
}

impl<T> Placed<'_, T> {
    /// Where the piece ends, from the left edge of the line.
    pub fn right(&self) -> f32 {
        match self {
            Self::Words { x, width, .. } | Self::Chip { x, width, .. } => x + width,
        }
    }
}

/// `line` laid out in letters `size` big: its words and chips in order, each from the right of the
/// one before. `shape` measures a piece of words at a size and says how wide it is, along with
/// whatever else the caller keeps of it. Returns the pieces and how far the line reaches, which a
/// line that is centered is centered by.
pub fn lay_line<T>(
    line: &str,
    size: f32,
    mut shape: impl FnMut(&str, f32) -> (T, f32),
) -> (Vec<Placed<'_, T>>, f32) {
    let pad = size * CHIP_PAD;
    let mut x = 0.0;
    let mut placed = Vec::new();
    for piece in pieces(line) {
        match piece {
            Piece::Words("") => {}
            Piece::Words(text) => {
                let (shaped, width) = shape(text, size);
                placed.push(Placed::Words {
                    x,
                    width,
                    text,
                    shaped,
                });
                x += width;
            }
            Piece::Place(found) => {
                let label = found.reference.label();
                let (shaped, label_width) = shape(&label, size * CHIP_LABEL);
                let width = pad * 3.0 + size * CHIP_ICON + label_width;
                placed.push(Placed::Chip {
                    x,
                    width,
                    label,
                    shaped,
                    reference: found.reference,
                    link: found.range,
                });
                x += width + pad;
            }
        }
    }
    let reach = placed.last().map_or(0.0, Placed::right);
    (placed, reach)
}

/// Where the parts of a chip are in a line `line_height` tall whose chip starts at `x`, `width`
/// wide, for letters `size` big: all in the line's own units, from the left edge of the line and
/// the top of its box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChipBox {
    /// The pill behind the chip: where its top left corner is and how big it is.
    pub pill: ([f32; 2], [f32; 2]),
    /// The square of the icon: where its top left corner is and how big a side is.
    pub icon: ([f32; 2], f32),
    /// Where the label's own box starts: its left edge and its top, which is as tall as
    /// [`CHIP_LABEL_LINE`] says.
    pub label: [f32; 2],
}

impl ChipBox {
    /// The parts of the chip that starts at `x` and is `width` wide.
    pub fn new(x: f32, width: f32, size: f32, line_height: f32) -> Self {
        let pad = size * CHIP_PAD;
        let height = line_height * CHIP_HEIGHT;
        let top = (line_height - height) / 2.0;
        let glyph = size * CHIP_ICON;
        let label_height = size * CHIP_LABEL * CHIP_LABEL_LINE;
        Self {
            pill: ([x, top], [width, height]),
            icon: ([x + pad, top + (height - glyph) / 2.0], glyph),
            label: [x + pad * 2.0 + glyph, (line_height - label_height) / 2.0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every letter is `size` wide.
    fn measure(text: &str, size: f32) -> ((), f32) {
        #[allow(clippy::cast_precision_loss)]
        ((), text.chars().count() as f32 * size)
    }

    #[test]
    fn a_line_with_no_reference_is_one_stretch_of_words() {
        let (placed, reach) = lay_line("abc", 10.0, measure);
        assert_eq!(placed.len(), 1);
        assert!((reach - 30.0).abs() < 1e-4);
        assert_eq!(lay_line("", 10.0, measure).0.len(), 0);
    }

    #[test]
    fn a_chip_has_room_for_its_icon_and_its_edges_and_the_words_after_it_follow() {
        let link = FileRef::new(None, "src/a.rs", Some(1), "").markdown();
        let text = format!("x {link} y");
        let (placed, reach) = lay_line(&text, 10.0, measure);
        let [
            Placed::Words { .. },
            Placed::Chip {
                x, width, label, ..
            },
            Placed::Words { x: after, .. },
        ] = placed.as_slice()
        else {
            panic!("words, a chip and words: {placed:?}");
        };
        assert_eq!(label, "a.rs:1");
        assert!((x - 20.0).abs() < 1e-4);
        // Three sides, the icon and the label, which is a little smaller than the words.
        let expected = 10.0 * (CHIP_PAD * 3.0 + CHIP_ICON) + 6.0 * 10.0 * CHIP_LABEL;
        assert!((width - expected).abs() < 1e-3, "{width} {expected}");
        assert!((after - (x + width + 10.0 * CHIP_PAD)).abs() < 1e-3);
        assert!(reach > *after);
    }

    #[test]
    fn a_chip_at_the_end_of_a_line_reaches_as_far_as_the_chip() {
        let link = FileRef::new(None, "a.rs", None, "").markdown();
        let (placed, reach) = lay_line(&link, 10.0, measure);
        let [Placed::Chip { x, width, .. }] = placed.as_slice() else {
            panic!("a chip");
        };
        assert!((reach - (x + width)).abs() < 1e-4);
    }

    #[test]
    fn the_parts_of_a_chip_sit_inside_its_pill() {
        let chip = ChipBox::new(5.0, 60.0, 20.0, 26.0);
        let ([left, top], [width, height]) = chip.pill;
        assert!((height - 26.0 * CHIP_HEIGHT).abs() < 1e-4);
        assert!((top - (26.0 - height) / 2.0).abs() < 1e-4);
        let ([icon_left, icon_top], side) = chip.icon;
        assert!(icon_left > left && icon_left + side < left + width);
        assert!(icon_top >= top && icon_top + side <= top + height);
        assert!(chip.label[0] > icon_left + side);
    }
}
