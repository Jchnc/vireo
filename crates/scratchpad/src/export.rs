//! Drawing a drawing into a PNG.

use std::io;

use tiny_skia::{
    FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform,
};
use ttf_parser::{Face, OutlineBuilder};

use crate::drawing::{Element, Ink, Saved, Shape, arrow_head, text_extent};

/// The room left around the elements, in canvas units.
const MARGIN: f32 = 24.0;
/// The longest side of the picture, in pixels.
const LONGEST_SIDE: f32 = 8192.0;

/// The colors a drawing is exported in, which the interface takes from the theme in use so that
/// the picture looks as the drawing does on screen.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// The color behind the drawing.
    pub background: [u8; 3],
    /// The color of each [`Ink`], in the order of [`Ink::ALL`].
    pub inks: [[u8; 3]; 6],
}

impl Palette {
    fn ink(&self, ink: Ink) -> [u8; 3] {
        let at = Ink::ALL.iter().position(|&one| one == ink).unwrap_or(0);
        self.inks[at]
    }
}

/// What an export made.
pub struct Exported {
    /// The PNG file.
    pub png: Vec<u8>,
    /// Whether text was left out, for there was no font to draw it with.
    pub text_skipped: bool,
}

/// Draws everything on the drawing into a PNG at `scale` pixels to a canvas unit, in `palette`.
/// Text is drawn from the outlines of `font`, a TrueType or OpenType file, and left out when
/// there is none.
pub fn export_png(
    drawing: &Saved,
    palette: &Palette,
    font: Option<&[u8]>,
    scale: f32,
) -> io::Result<Exported> {
    let Some((min, max)) = drawing.bounds() else {
        return Err(invalid("the drawing is empty"));
    };
    let (min, max) = (
        [min[0] - MARGIN, min[1] - MARGIN],
        [max[0] + MARGIN, max[1] + MARGIN],
    );
    let scale = scale
        .min(LONGEST_SIDE / (max[0] - min[0]).max(max[1] - min[1]))
        .max(0.01);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (width, height) = (
        ((max[0] - min[0]) * scale).ceil() as u32,
        ((max[1] - min[1]) * scale).ceil() as u32,
    );
    let mut pixmap = Pixmap::new(width.max(1), height.max(1))
        .ok_or_else(|| invalid("the picture would be too large"))?;
    let [r, g, b] = palette.background;
    pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    let transform = Transform::from_translate(-min[0], -min[1]).post_scale(scale, scale);
    let face = font.and_then(|bytes| Face::parse(bytes, 0).ok());
    let mut text_skipped = false;
    for element in &drawing.elements {
        let [r, g, b] = palette.ink(element.ink);
        let mut paint = Paint::default();
        paint.set_color_rgba8(r, g, b, 255);
        paint.anti_alias = true;
        match (&element.shape, &face) {
            (Shape::Text { .. }, None) => text_skipped = true,
            _ => draw(&mut pixmap, element, face.as_ref(), &paint, transform),
        }
    }
    let png = pixmap
        .encode_png()
        .map_err(|err| io::Error::other(err.to_string()))?;
    Ok(Exported { png, text_skipped })
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn draw(
    pixmap: &mut Pixmap,
    element: &Element,
    face: Option<&Face<'_>>,
    paint: &Paint<'_>,
    transform: Transform,
) {
    let stroke = Stroke {
        width: element.width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    let mut line = |path: Option<Path>| {
        if let Some(path) = path {
            pixmap.stroke_path(&path, paint, &stroke, transform, None);
        }
    };
    match &element.shape {
        Shape::Stroke { points } => match points.as_slice() {
            [] => {}
            [only] | [only, _] if points.first() == points.last() => {
                let dot = PathBuilder::from_circle(only[0], only[1], element.width / 2.0);
                if let Some(dot) = dot {
                    pixmap.fill_path(&dot, paint, FillRule::Winding, transform, None);
                }
            }
            [first, rest @ ..] => {
                let mut builder = PathBuilder::new();
                builder.move_to(first[0], first[1]);
                for point in rest {
                    builder.line_to(point[0], point[1]);
                }
                line(builder.finish());
            }
        },
        Shape::Rect { min, max } => {
            line(Rect::from_ltrb(min[0], min[1], max[0], max[1]).map(PathBuilder::from_rect));
        }
        Shape::Ellipse { min, max } => {
            line(Rect::from_ltrb(min[0], min[1], max[0], max[1]).and_then(PathBuilder::from_oval));
        }
        Shape::Arrow { from, to } => {
            let mut builder = PathBuilder::new();
            builder.move_to(from[0], from[1]);
            builder.line_to(to[0], to[1]);
            for wing in arrow_head(*from, *to, element.width) {
                builder.move_to(to[0], to[1]);
                builder.line_to(wing[0], wing[1]);
            }
            line(builder.finish());
        }
        Shape::Text { at, text, size } => {
            if let Some(face) = face
                && let Some(path) = text_path(face, text, *at, *size)
            {
                pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
            }
        }
    }
}

/// The outlines of `text` set at `size` with its box's top left at `at`, on the baseline the
/// interface puts it on: centered in a line a third taller than the letters.
fn text_path(face: &Face<'_>, text: &str, at: [f32; 2], size: f32) -> Option<Path> {
    let units = f32::from(face.units_per_em());
    let scale = size / units;
    let ascent = f32::from(face.ascender()) * scale;
    let descent = f32::from(face.descender()) * scale;
    let line = text_extent("", size)[1];
    let baseline = at[1] + (line - (ascent - descent)) / 2.0 + ascent;
    let mut outline = Outline {
        builder: PathBuilder::new(),
        scale,
        x: at[0],
        y: baseline,
    };
    for ch in text.chars() {
        if let Some(glyph) = face.glyph_index(ch) {
            face.outline_glyph(glyph, &mut outline);
            outline.x += f32::from(face.glyph_hor_advance(glyph).unwrap_or(0)) * scale;
        } else {
            outline.x += size * 0.5;
        }
    }
    outline.builder.finish()
}

/// Collects a glyph's outline as a path, turned upside down: fonts count up from the baseline.
struct Outline {
    builder: PathBuilder,
    scale: f32,
    x: f32,
    y: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.builder.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.builder.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::Board;

    const PALETTE: Palette = Palette {
        background: [255, 255, 255],
        inks: [
            [0, 0, 0],
            [255, 0, 0],
            [255, 160, 0],
            [0, 160, 0],
            [0, 0, 255],
            [140, 0, 255],
        ],
    };

    fn board() -> Board {
        let mut board = Board::new("t");
        board.add(
            Shape::rect([0.0, 0.0], [100.0, 60.0]).expect("big"),
            Ink::Red,
            4.0,
        );
        board.add(
            Shape::Stroke {
                points: vec![[0.0, 0.0], [50.0, 30.0], [100.0, 0.0]],
            },
            Ink::Blue,
            3.0,
        );
        board
    }

    fn decode(png: &[u8]) -> Pixmap {
        Pixmap::decode_png(png).expect("a PNG")
    }

    #[test]
    fn a_drawing_becomes_a_png_of_the_size_of_its_content() {
        let exported = export_png(&board().saved(), &PALETTE, None, 2.0).expect("exports");
        assert!(exported.png.starts_with(b"\x89PNG"));
        assert!(!exported.text_skipped);
        let picture = decode(&exported.png);
        // 100 wide, 60 high, a margin of 24 and half a line's thickness on every side.
        assert!(picture.width() >= 2 * 148 && picture.width() < 2 * 160);
        assert!(picture.height() >= 2 * 108 && picture.height() < 2 * 120);
    }

    #[test]
    fn the_background_and_the_inks_are_the_palettes() {
        let picture = decode(
            &export_png(&board().saved(), &PALETTE, None, 1.0)
                .expect("exports")
                .png,
        );
        let corner = picture.pixel(1, 1).expect("in range");
        assert_eq!(
            (corner.red(), corner.green(), corner.blue()),
            (255, 255, 255)
        );
        // The top left corner of the rectangle sits at the margin, plus its half thickness.
        let on_line = picture.pixel(60, 24).expect("in range");
        assert!(
            on_line.red() > 200 && on_line.green() < 80,
            "red where the rectangle is"
        );
    }

    #[test]
    fn an_empty_drawing_cannot_be_exported() {
        assert!(export_png(&Board::new("t").saved(), &PALETTE, None, 1.0).is_err());
    }

    #[test]
    fn text_without_a_font_is_reported_as_left_out() {
        let mut board = board();
        board.add(
            Shape::text([10.0, 10.0], "hi").expect("not blank"),
            Ink::Ink,
            2.0,
        );
        assert!(
            export_png(&board.saved(), &PALETTE, None, 1.0)
                .expect("exports")
                .text_skipped
        );
    }

    #[test]
    fn a_huge_drawing_is_scaled_down_to_fit() {
        let mut board = Board::new("t");
        board.add(
            Shape::rect([0.0, 0.0], [20000.0, 100.0]).expect("big"),
            Ink::Ink,
            2.0,
        );
        let picture = decode(
            &export_png(&board.saved(), &PALETTE, None, 4.0)
                .expect("exports")
                .png,
        );
        assert!(picture.width() <= 8193);
    }

    #[test]
    fn a_dot_is_drawn() {
        let mut board = Board::new("t");
        board.add(
            Shape::Stroke {
                points: vec![[50.0, 50.0], [50.0, 50.0]],
            },
            Ink::Ink,
            12.0,
        );
        let picture = decode(
            &export_png(&board.saved(), &PALETTE, None, 1.0)
                .expect("exports")
                .png,
        );
        let center = picture
            .pixel(picture.width() / 2, picture.height() / 2)
            .expect("in range");
        assert!(center.red() < 60);
    }
}
