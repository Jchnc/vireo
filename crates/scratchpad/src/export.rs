//! Drawing a drawing into a PNG.

use std::io;

use tiny_skia::{
    ColorU8, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Rect, Stroke, Transform,
};
use ttf_parser::{Face, OutlineBuilder};

use crate::drawing::{Element, Ink, Saved, Shape, arrow_head, text_extent};
use crate::images::{ImageStore, MAX_PIXELS};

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
    /// How many pictures were left out, for their files could not be read.
    pub images_skipped: usize,
}

/// Draws everything on the drawing into a PNG at `scale` pixels to a canvas unit, in `palette`.
/// Text is drawn from the outlines of `font`, a TrueType or OpenType file, and left out when
/// there is none. The pictures are read from `images` and drawn first, under the lines, as they
/// are on the canvas.
pub fn export_png(
    drawing: &Saved,
    palette: &Palette,
    font: Option<&[u8]>,
    scale: f32,
    images: Option<&ImageStore>,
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
    let mut images_skipped = 0;
    for element in drawing.elements.iter().filter(|element| element.is_image()) {
        if !draw_image(&mut pixmap, element, images, transform, scale) {
            images_skipped += 1;
        }
    }
    for element in drawing
        .elements
        .iter()
        .filter(|element| !element.is_image())
    {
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
    Ok(Exported {
        png,
        text_skipped,
        images_skipped,
    })
}

/// Draws a picture over its box, and reports whether it could: its file may be gone. The
/// picture is decoded no bigger than it is drawn.
fn draw_image(
    pixmap: &mut Pixmap,
    element: &Element,
    images: Option<&ImageStore>,
    transform: Transform,
    scale: f32,
) -> bool {
    let Shape::Image { min, max, file } = &element.shape else {
        return true;
    };
    let Some(store) = images else {
        return false;
    };
    let (width, height) = (max[0] - min[0], max[1] - min[1]);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = ((width.max(height) * scale).ceil() as u32).clamp(1, LONGEST_SIDE as u32);
    let Ok(decoded) = store.decode(file, side) else {
        return false;
    };
    let pixels = u64::from(decoded.width) * u64::from(decoded.height);
    let Some(mut picture) =
        Pixmap::new(decoded.width, decoded.height).filter(|_| pixels <= MAX_PIXELS)
    else {
        return false;
    };
    let (rows, _) = decoded.rgba.as_chunks::<4>();
    for (pixel, [r, g, b, a]) in picture.pixels_mut().iter_mut().zip(rows) {
        *pixel = ColorU8::from_rgba(*r, *g, *b, *a).premultiply();
    }
    #[allow(clippy::cast_precision_loss)]
    let fit = Transform::from_scale(width / decoded.width as f32, height / decoded.height as f32)
        .post_translate(min[0], min[1])
        .post_concat(transform);
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    pixmap.draw_pixmap(0, 0, picture.as_ref(), &paint, fit, None);
    true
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
                && let Some(path) = text_path(face, &crate::plain_text(text), *at, *size)
            {
                pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
            }
        }
        // Drawn before everything else, by `draw_image`.
        Shape::Image { .. } => {}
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
        let exported = export_png(&board().saved(), &PALETTE, None, 2.0, None).expect("exports");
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
            &export_png(&board().saved(), &PALETTE, None, 1.0, None)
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
        assert!(export_png(&Board::new("t").saved(), &PALETTE, None, 1.0, None).is_err());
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
            export_png(&board.saved(), &PALETTE, None, 1.0, None)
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
            &export_png(&board.saved(), &PALETTE, None, 4.0, None)
                .expect("exports")
                .png,
        );
        assert!(picture.width() <= 8193);
    }

    /// A drawing of a red picture 100 by 100 with a blue line across it, and the folder of its
    /// pictures.
    fn with_picture() -> (tempfile::TempDir, ImageStore, Board) {
        let dir = tempfile::tempdir().expect("a folder");
        let store = ImageStore::new(dir.path().join("d.images"));
        let mut red = Pixmap::new(8, 8).expect("a pixmap");
        red.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let added = store
            .add(&red.encode_png().expect("encodes"))
            .expect("added");
        let mut board = Board::new("t");
        board.add(
            Shape::image([0.0, 0.0], [100.0, 100.0], &added.file),
            Ink::Ink,
            1.0,
        );
        (dir, store, board)
    }

    #[test]
    fn a_picture_is_drawn_over_its_box() {
        let (_dir, store, board) = with_picture();
        let exported =
            export_png(&board.saved(), &PALETTE, None, 1.0, Some(&store)).expect("exports");
        assert_eq!(exported.images_skipped, 0);
        let picture = decode(&exported.png);
        let middle = picture
            .pixel(picture.width() / 2, picture.height() / 2)
            .expect("in range");
        assert!(
            middle.red() > 240 && middle.green() < 20,
            "red inside the box"
        );
        let corner = picture.pixel(2, 2).expect("in range");
        assert_eq!(
            (corner.red(), corner.green(), corner.blue()),
            (255, 255, 255),
            "the margin is the background"
        );
    }

    #[test]
    fn lines_are_drawn_over_a_picture_whatever_the_order_they_were_added_in() {
        let (_dir, store, mut board) = with_picture();
        board.add(
            Shape::Stroke {
                points: vec![[0.0, 50.0], [100.0, 50.0]],
            },
            Ink::Blue,
            10.0,
        );
        // A second picture, added after the line, goes under it all the same.
        let file = board.image_files()[0].to_owned();
        board.add(
            Shape::image([0.0, 0.0], [100.0, 100.0], &file),
            Ink::Ink,
            1.0,
        );
        let exported =
            export_png(&board.saved(), &PALETTE, None, 1.0, Some(&store)).expect("exports");
        let picture = decode(&exported.png);
        let on_line = picture
            .pixel(picture.width() / 2, picture.height() / 2)
            .expect("in range");
        assert!(
            on_line.blue() > 200 && on_line.red() < 60,
            "the line is on top"
        );
    }

    #[test]
    fn a_picture_that_cannot_be_read_is_left_out_and_counted() {
        let (_dir, store, board) = with_picture();
        let file = board.image_files()[0].to_owned();
        std::fs::remove_file(store.path(&file).expect("a name of ours")).expect("removed");
        let exported =
            export_png(&board.saved(), &PALETTE, None, 1.0, Some(&store)).expect("exports");
        assert_eq!(exported.images_skipped, 1);
        let without = export_png(&board.saved(), &PALETTE, None, 1.0, None).expect("exports");
        assert_eq!(without.images_skipped, 1);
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
            &export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .png,
        );
        let center = picture
            .pixel(picture.width() / 2, picture.height() / 2)
            .expect("in range");
        assert!(center.red() < 60);
    }
}
