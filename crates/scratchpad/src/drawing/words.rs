//! Text set in outlines. A window cannot turn the letters it draws, so a text or a label that is
//! turned is drawn from the outlines of the font's glyphs, which are paths like any other; so
//! is the text of a drawing that is exported as a picture, which has no window to draw it.

use ttf_parser::{Face, OutlineBuilder};

use super::geometry::{Pt, rotate};
use super::path::Seg;
use super::shape::{Element, LINE_HEIGHT, Shape, text_extent};
use crate::plain_text;

/// How wide a letter the font has no glyph for is taken to be, in letter heights.
const MISSING: f32 = 0.5;

impl Element {
    /// The outlines of the words of the element, in canvas units and turned as the element is:
    /// all of a text, the label of a shape, which is in the middle of it. A reference in it is
    /// set as the label its chip shows. `font` is a TrueType or OpenType file; there are no
    /// outlines when it cannot be read or the element has no words.
    pub fn words_outline(&self, font: &[u8]) -> Vec<Seg> {
        let Ok(face) = Face::parse(font, 0) else {
            return Vec::new();
        };
        let (text, size) = match &self.shape {
            Shape::Text { text, size, .. } => (plain_text(text), *size),
            _ if !self.label.is_empty() => (plain_text(&self.label), self.label_size),
            _ => return Vec::new(),
        };
        let Some(frame) = self.frame() else {
            return Vec::new();
        };
        let lines: Vec<&str> = text.lines().collect();
        let widths: Vec<f32> = lines
            .iter()
            .map(|line| advance(&face, line, size))
            .collect();
        let widest = widths.iter().copied().fold(0.0, f32::max);
        let height = text_extent(&text, size)[1];
        let centered = !matches!(self.shape, Shape::Text { .. });
        let top_left = match &self.shape {
            Shape::Text { at, .. } => *at,
            _ => [
                frame.center[0] - widest / 2.0,
                frame.center[1] - height / 2.0,
            ],
        };
        let mut segs = Vec::new();
        for (row, (line, width)) in lines.iter().zip(&widths).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let top = top_left[1] + row as f32 * size * LINE_HEIGHT;
            let left = top_left[0]
                + if centered {
                    (widest - width) / 2.0
                } else {
                    0.0
                };
            segs.extend(line_outline(&face, line, [left, top], size));
        }
        if self.angle != 0.0 {
            for seg in &mut segs {
                turn(seg, frame.center, self.angle);
            }
        }
        segs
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
/// interface puts it on: centered in a line taller than the letters.
fn line_outline(face: &Face<'_>, line: &str, at: Pt, size: f32) -> Vec<Seg> {
    let scale = size / f32::from(face.units_per_em());
    let ascent = f32::from(face.ascender()) * scale;
    let descent = f32::from(face.descender()) * scale;
    let box_height = size * LINE_HEIGHT;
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
        assert_eq!(rect.words_outline(&[1, 2, 3]), []);
        assert_eq!(text(0.0).words_outline(&[1, 2, 3]), [], "no font");
    }

    #[test]
    fn upright_words_lie_inside_the_box_of_the_text() {
        let Some(font) = font() else { return };
        let element = text(0.0);
        let (low, high) = reach(&element.words_outline(&font));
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
        let (low, high) = reach(&upright.words_outline(&font));
        let (turned_low, turned_high) = reach(&quarter.words_outline(&font));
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
        let (low, high) = reach(&rect.words_outline(&font));
        assert!((f32::midpoint(low[0], high[0]) - 100.0).abs() < 4.0);
        assert!((f32::midpoint(low[1], high[1]) - 50.0).abs() < 10.0);
        rect.angle = std::f32::consts::FRAC_PI_2;
        let (low, high) = reach(&rect.words_outline(&font));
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
        let segs = element.words_outline(&font);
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

    #[test]
    fn a_reference_is_set_as_the_label_its_chip_shows() {
        let Some(font) = font() else { return };
        let link = crate::FileRef::new(None, "src/main.rs", Some(12), "").markdown();
        let mut linked = text(0.0);
        let mut plain = text(0.0);
        for (element, words) in [
            (&mut linked, format!("see {link} now")),
            (&mut plain, "see main.rs:12 now".to_owned()),
        ] {
            let Shape::Text { text, .. } = &mut element.shape else {
                panic!("text");
            };
            *text = words;
        }
        assert_eq!(linked.words_outline(&font), plain.words_outline(&font));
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
