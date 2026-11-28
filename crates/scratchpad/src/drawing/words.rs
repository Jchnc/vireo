//! Text set in outlines. A window cannot turn the letters it draws, so a text or a label that is
//! turned is drawn from the outlines of the font's glyphs, which are paths like any other; so
//! is the text of a drawing that is exported as a picture, which has no window to draw it.
//!
//! A reference in the words is a chip: its label is set in outlines like the rest, and the pill
//! behind it and the box of its icon are handed back as boxes, for the caller to fill and to draw
//! the icon in, turned as the words are.

use std::ops::Range;

use ttf_parser::{Face, OutlineBuilder};

use super::chips::{CHIP_LABEL, CHIP_LABEL_LINE, CHIP_ROUND, ChipBox, Placed, lay_line};
use super::geometry::{Pt, rotate};
use super::path::{Seg, rect_path};
use super::shape::{Element, LINE_HEIGHT, Shape, text_extent};
use super::xform::Frame;
use crate::FileRef;

/// How wide a letter the font has no glyph for is taken to be, in letter heights.
const MISSING: f32 = 0.5;

/// A chip as it is drawn turned: where it is, and what it points at.
#[derive(Clone, Debug, PartialEq)]
pub struct ChipDrawing {
    /// The pill behind its label, as a box turned with the words.
    pub pill: Frame,
    /// How round the corners of the pill are, in canvas units.
    pub radius: f32,
    /// The square the icon of the file is drawn in, turned with the words.
    pub icon: Frame,
    /// What it points at.
    pub reference: FileRef,
    /// Where its link is in the words, in bytes.
    pub link: Range<usize>,
}

impl ChipDrawing {
    /// The outline of the pill, as it is turned.
    pub fn pill_path(&self) -> Vec<Seg> {
        rect_path(&|p| self.pill.to_canvas(p), self.pill.half, self.radius)
    }

    /// Whether the canvas point `at` is on the chip, as it is turned.
    pub fn covers(&self, at: Pt) -> bool {
        let local = self.pill.to_local(at);
        local[0].abs() <= self.pill.half[0] && local[1].abs() <= self.pill.half[1]
    }
}

/// The words of an element drawn as outlines.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WordsDrawing {
    /// The letters, which are filled in the ink of the element: those of the words, and the labels
    /// of the chips.
    pub letters: Vec<Seg>,
    /// The chips, whose pills are tinted behind the letters.
    pub chips: Vec<ChipDrawing>,
}

impl Element {
    /// The words of the element drawn from the outlines of `font`, in canvas units and turned as
    /// the element is: all of a text, the label of a shape, which is in the middle of it. A
    /// reference in it is set as the chip it is. `font` is a TrueType or OpenType file; there is
    /// nothing drawn when it cannot be read or the element has no words.
    pub fn words(&self, font: &[u8]) -> WordsDrawing {
        let mut drawing = WordsDrawing::default();
        let Ok(face) = Face::parse(font, 0) else {
            return drawing;
        };
        let (text, size) = match &self.shape {
            Shape::Text { text, size, .. } => (text.as_str(), *size),
            _ if !self.label.is_empty() => (self.label.as_str(), self.label_size),
            _ => return drawing,
        };
        let Some(frame) = self.frame() else {
            return drawing;
        };
        let line_height = size * LINE_HEIGHT;
        let lines = lines_of(text);
        let laid: Vec<_> = lines
            .iter()
            .map(|(_, line)| lay_line(line, size, |words, size| ((), advance(&face, words, size))))
            .collect();
        let widest = laid.iter().map(|(_, reach)| *reach).fold(0.0, f32::max);
        let centered = !matches!(self.shape, Shape::Text { .. });
        let top_left = match &self.shape {
            Shape::Text { at, .. } => *at,
            _ => [
                frame.center[0] - widest / 2.0,
                frame.center[1] - text_extent(text, size)[1] / 2.0,
            ],
        };
        for (row, ((start, _), (placed, reach))) in lines.iter().zip(&laid).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let top = top_left[1] + row as f32 * line_height;
            let left = top_left[0]
                + if centered {
                    (widest - reach) / 2.0
                } else {
                    0.0
                };
            for piece in placed {
                match piece {
                    Placed::Words { x, text, .. } => drawing.letters.extend(line_outline(
                        &face,
                        text,
                        [left + x, top],
                        (size, line_height),
                    )),
                    Placed::Chip {
                        x,
                        width,
                        label,
                        reference,
                        link,
                        ..
                    } => {
                        let parts = ChipBox::new(*x, *width, size, line_height);
                        let label_size = size * CHIP_LABEL;
                        drawing.letters.extend(line_outline(
                            &face,
                            label,
                            [left + parts.label[0], top + parts.label[1]],
                            (label_size, label_size * CHIP_LABEL_LINE),
                        ));
                        let ([pill_x, pill_y], pill) = parts.pill;
                        let ([icon_x, icon_y], icon) = parts.icon;
                        drawing.chips.push(ChipDrawing {
                            pill: boxed([left + pill_x, top + pill_y], pill),
                            radius: size * CHIP_ROUND,
                            icon: boxed([left + icon_x, top + icon_y], [icon, icon]),
                            reference: reference.clone(),
                            link: start + link.start..start + link.end,
                        });
                    }
                }
            }
        }
        if self.angle != 0.0 {
            for seg in &mut drawing.letters {
                turn(seg, frame.center, self.angle);
            }
            for chip in &mut drawing.chips {
                for part in [&mut chip.pill, &mut chip.icon] {
                    part.center = rotate(part.center, frame.center, self.angle);
                    part.angle = self.angle;
                }
            }
        }
        drawing
    }

    /// The reference whose chip is under the canvas point `at` in the words of the element when
    /// they are set from `font`, and where its link is in them, in bytes.
    pub fn chip_at(&self, font: &[u8], at: Pt) -> Option<(FileRef, Range<usize>)> {
        self.words(font)
            .chips
            .into_iter()
            .find(|chip| chip.covers(at))
            .map(|chip| (chip.reference, chip.link))
    }
}

/// The lines of `text`, each with where it starts in the text, in bytes.
fn lines_of(text: &str) -> Vec<(usize, &str)> {
    let mut start = 0;
    text.split_inclusive('\n')
        .map(|raw| {
            let at = start;
            start += raw.len();
            (at, raw.trim_end_matches(['\n', '\r']))
        })
        .collect()
}

/// The upright box whose top left corner is at `at` and whose sides are `size`.
fn boxed(at: Pt, size: Pt) -> Frame {
    Frame {
        center: [at[0] + size[0] / 2.0, at[1] + size[1] / 2.0],
        half: [size[0] / 2.0, size[1] / 2.0],
        angle: 0.0,
    }
}

/// How far the letters of `line` set at `size` reach.
fn advance(face: &Face<'_>, line: &str, size: f32) -> f32 {
    let scale = size / f32::from(face.units_per_em());
    line.chars()
        .map(|ch| {
            face.glyph_index(ch)
                .and_then(|glyph| face.glyph_hor_advance(glyph))
                .map_or(size * MISSING, |units| f32::from(units) * scale)
        })
        .sum()
}

/// The outlines of one line set at `size` with its box's top left at `at`, on the baseline the
/// interface puts it on: centered in a box `box_height` tall.
fn line_outline(face: &Face<'_>, line: &str, at: Pt, (size, box_height): (f32, f32)) -> Vec<Seg> {
    let scale = size / f32::from(face.units_per_em());
    let ascent = f32::from(face.ascender()) * scale;
    let descent = f32::from(face.descender()) * scale;
    let mut outline = Outline {
        segs: Vec::new(),
        scale,
        x: at[0],
        y: at[1] + (box_height - (ascent - descent)) / 2.0 + ascent,
        pen: [0.0, 0.0],
    };
    for ch in line.chars() {
        if let Some(glyph) = face.glyph_index(ch) {
            face.outline_glyph(glyph, &mut outline);
            outline.x += f32::from(face.glyph_hor_advance(glyph).unwrap_or(0)) * scale;
        } else {
            outline.x += size * MISSING;
        }
    }
    outline.segs
}

/// Turns the points of a piece of a path by `angle` about `center`.
fn turn(seg: &mut Seg, center: Pt, angle: f32) {
    let by = |p: &mut Pt| *p = rotate(*p, center, angle);
    match seg {
        Seg::Move(p) | Seg::Line(p) => by(p),
        Seg::Cubic(a, b, p) => {
            by(a);
            by(b);
            by(p);
        }
        Seg::Close => {}
    }
}

/// Collects a glyph's outline as path pieces, turned upside down: fonts count up from the
/// baseline. Curves of one control point become curves of two, which a path has no other kind
/// of.
struct Outline {
    segs: Vec<Seg>,
    scale: f32,
    x: f32,
    y: f32,
    /// Where the last piece ended.
    pen: Pt,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> Pt {
        [self.x + x * self.scale, self.y - y * self.scale]
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pen = self.at(x, y);
        self.segs.push(Seg::Move(self.pen));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pen = self.at(x, y);
        self.segs.push(Seg::Line(self.pen));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (control, end) = (self.at(x1, y1), self.at(x, y));
        let toward = |from: Pt, to: Pt| {
            [
                from[0] + (to[0] - from[0]) * 2.0 / 3.0,
                from[1] + (to[1] - from[1]) * 2.0 / 3.0,
            ]
        };
        let first = toward(self.pen, control);
        let second = toward(end, control);
        self.segs.push(Seg::Cubic(first, second, end));
        self.pen = end;
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let end = self.at(x, y);
        self.segs
            .push(Seg::Cubic(self.at(x1, y1), self.at(x2, y2), end));
        self.pen = end;
    }

    fn close(&mut self) {
        self.segs.push(Seg::Close);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::Style;

    /// A font that is on the machine, when one is: the tests that need glyphs are skipped
    /// without it.
    fn font() -> Option<Vec<u8>> {
        let windows = std::env::var_os("WINDIR").map(std::path::PathBuf::from);
        let places = windows
            .map(|dir| dir.join("Fonts/segoeui.ttf"))
            .into_iter()
            .chain([
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(),
                "/System/Library/Fonts/Supplemental/Arial.ttf".into(),
            ]);
        places
            .into_iter()
            .find_map(|place| std::fs::read(place).ok())
    }

    fn text(angle: f32) -> Element {
        let mut element = Element::new(
            1,
            Shape::text([100.0, 100.0], "Hi", 20.0).expect("text"),
            &Style::default(),
        );
        element.angle = angle;
        element
    }

    fn reach(segs: &[Seg]) -> (Pt, Pt) {
        let mut low = [f32::MAX; 2];
        let mut high = [f32::MIN; 2];
        for seg in segs {
            let points: Vec<Pt> = match *seg {
                Seg::Move(p) | Seg::Line(p) => vec![p],
                Seg::Cubic(a, b, p) => vec![a, b, p],
                Seg::Close => vec![],
            };
            for p in points {
                low = [low[0].min(p[0]), low[1].min(p[1])];
                high = [high[0].max(p[0]), high[1].max(p[1])];
            }
        }
        (low, high)
    }

    #[test]
    fn words_that_are_not_text_have_no_outline() {
        let rect = Element::new(
            1,
            Shape::rect([0.0, 0.0], [10.0, 10.0]).expect("big"),
            &Style::default(),
        );
        assert_eq!(rect.words(&[1, 2, 3]), WordsDrawing::default());
        assert_eq!(
            text(0.0).words(&[1, 2, 3]),
            WordsDrawing::default(),
            "no font"
        );
    }

    #[test]
    fn upright_words_lie_inside_the_box_of_the_text() {
        let Some(font) = font() else { return };
        let element = text(0.0);
        let (low, high) = reach(&element.words(&font).letters);
        let (min, max) = element.extent();
        assert!(
            low[0] >= min[0] - 1.0 && high[0] <= max[0] + 4.0,
            "{low:?} {high:?}"
        );
        assert!(low[1] >= min[1] - 2.0 && high[1] <= max[1] + 2.0);
    }

    #[test]
    fn turned_words_are_turned_about_the_middle_of_the_box() {
        let Some(font) = font() else { return };
        let upright = text(0.0);
        let quarter = text(std::f32::consts::FRAC_PI_2);
        let (low, high) = reach(&upright.words(&font).letters);
        let (turned_low, turned_high) = reach(&quarter.words(&font).letters);
        // A quarter turn swaps the width and the height of what the letters take.
        let (w, h) = (high[0] - low[0], high[1] - low[1]);
        let (tw, th) = (
            turned_high[0] - turned_low[0],
            turned_high[1] - turned_low[1],
        );
        assert!(
            (w - th).abs() < 0.5 && (h - tw).abs() < 0.5,
            "{w} {h} {tw} {th}"
        );
        let center = quarter.frame().expect("a box").center;
        let middle = [
            f32::midpoint(turned_low[0], turned_high[0]),
            f32::midpoint(turned_low[1], turned_high[1]),
        ];
        assert!((middle[0] - center[0]).abs() < 8.0 && (middle[1] - center[1]).abs() < 8.0);
    }

    #[test]
    fn a_label_is_set_in_the_middle_of_its_shape_and_turns_with_it() {
        let Some(font) = font() else { return };
        let mut rect = Element::new(
            1,
            Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big"),
            &Style::default(),
        );
        rect.label = "Label".to_owned();
        let (low, high) = reach(&rect.words(&font).letters);
        assert!((f32::midpoint(low[0], high[0]) - 100.0).abs() < 4.0);
        assert!((f32::midpoint(low[1], high[1]) - 50.0).abs() < 10.0);
        rect.angle = std::f32::consts::FRAC_PI_2;
        let (low, high) = reach(&rect.words(&font).letters);
        assert!(high[1] - low[1] > high[0] - low[0], "it stands upright now");
    }

    #[test]
    fn the_lines_of_a_text_stack_one_line_height_apart() {
        let Some(font) = font() else { return };
        let mut element = text(0.0);
        let Shape::Text { text, .. } = &mut element.shape else {
            panic!("text");
        };
        "H\nH".clone_into(text);
        let segs = element.words(&font).letters;
        let moves: Vec<Pt> = segs
            .iter()
            .filter_map(|seg| match seg {
                Seg::Move(p) => Some(*p),
                _ => None,
            })
            .collect();
        let (low, high) = reach(&segs);
        assert!(moves.len() >= 2);
        assert!(high[1] - low[1] > 20.0 * LINE_HEIGHT, "two lines tall");
    }

    /// A text of one line that says "see", a reference to `src/main.rs`, and "now".
    fn linked_text(angle: f32) -> Element {
        let link = FileRef::new(None, "src/main.rs", Some(12), "").markdown();
        let mut element = text(angle);
        let Shape::Text { text, .. } = &mut element.shape else {
            panic!("text");
        };
        *text = format!("see {link} now");
        element
    }

    #[test]
    fn a_reference_is_a_chip_with_its_label_set_in_it() {
        let Some(font) = font() else { return };
        let words = linked_text(0.0).words(&font);
        let [chip] = words.chips.as_slice() else {
            panic!("one chip: {:?}", words.chips);
        };
        assert_eq!(chip.reference.name(), "main.rs");
        assert!((chip.pill.half[1] * 2.0 - 20.0 * LINE_HEIGHT * 0.86).abs() < 1e-3);
        // The icon is inside the pill, and the letters of the label are inside it as well.
        assert!(chip.icon.center[0] > chip.pill.center[0] - chip.pill.half[0]);
        assert!(chip.icon.center[0] < chip.pill.center[0]);
        let plain = text(0.0).words(&font);
        assert!(words.letters.len() > plain.letters.len());
        assert_eq!(plain.chips.len(), 0);
    }

    #[test]
    fn the_link_of_a_chip_is_found_in_the_text_of_the_element() {
        let Some(font) = font() else { return };
        let element = linked_text(0.0);
        let Shape::Text { text, .. } = &element.shape else {
            panic!("text");
        };
        let chips = element.words(&font).chips;
        let [chip] = chips.as_slice() else {
            panic!("one chip");
        };
        assert_eq!(&text[chip.link.clone()], chip.reference.markdown());
    }

    #[test]
    fn a_chip_is_hit_where_it_is_after_the_text_is_turned() {
        let Some(font) = font() else { return };
        let element = linked_text(std::f32::consts::FRAC_PI_2);
        let center = element.frame().expect("a box").center;
        let upright = linked_text(0.0).words(&font).chips.remove(0);
        // The point on the chip, taken about the middle of the box as the text is turned.
        let turned = rotate(upright.pill.center, center, std::f32::consts::FRAC_PI_2);
        assert!(element.chip_at(&font, turned).is_some());
        assert!(element.chip_at(&font, upright.pill.center).is_none());
        assert!(
            element
                .chip_at(&font, [turned[0] + 400.0, turned[1]])
                .is_none()
        );
    }

    #[test]
    fn the_chips_of_a_label_are_centered_with_the_rest_of_its_line() {
        let Some(font) = font() else { return };
        let mut rect = Element::new(
            1,
            Shape::rect([0.0, 0.0], [300.0, 100.0]).expect("big"),
            &Style::default(),
        );
        rect.label = FileRef::new(None, "src/main.rs", Some(12), "").markdown();
        let chips = rect.words(&font).chips;
        let [chip] = chips.as_slice() else {
            panic!("one chip");
        };
        assert!((chip.pill.center[0] - 150.0).abs() < 2.0, "{:?}", chip.pill);
        assert!((chip.pill.center[1] - 50.0).abs() < 2.0, "{:?}", chip.pill);
    }

    #[test]
    fn a_curve_of_one_control_point_is_raised_to_two() {
        let mut outline = Outline {
            segs: Vec::new(),
            scale: 1.0,
            x: 0.0,
            y: 0.0,
            pen: [0.0, 0.0],
        };
        outline.move_to(0.0, 0.0);
        outline.quad_to(3.0, 0.0, 3.0, 3.0);
        let Some(Seg::Cubic(a, b, end)) = outline.segs.last().copied() else {
            panic!("a curve");
        };
        assert_eq!(end, [3.0, -3.0]);
        assert!((a[0] - 2.0).abs() < 1e-5 && a[1].abs() < 1e-5, "{a:?}");
        assert!(
            (b[0] - 3.0).abs() < 1e-5 && (b[1] + 1.0).abs() < 1e-5,
            "{b:?}"
        );
    }
}
