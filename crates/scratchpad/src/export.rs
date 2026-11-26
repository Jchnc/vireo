//! Drawing a drawing into a PNG.

use std::io;

use tiny_skia::{
    ColorU8, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Stroke, StrokeDash, Transform,
};
use ttf_parser::{Face, OutlineBuilder};

use crate::drawing::{
    Element, HATCH_WIDTH, Ink, LINE_HEIGHT, Saved, Seg, Shape, TINT_ALPHA, text_extent,
};
use crate::images::{ImageStore, MAX_PIXELS};
use crate::plain_text;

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
    pub inks: [[u8; 3]; Ink::ALL.len()],
    /// Whether the picture has no background at all, so that what is behind it shows.
    pub transparent: bool,
}

impl Palette {
    fn ink(&self, ink: Ink) -> [u8; 3] {
        let at = Ink::ALL.iter().position(|&one| one == ink).unwrap_or(0);
        self.inks[at]
    }

    /// A paint of `ink` that is `alpha` opaque.
    fn paint(&self, ink: Ink, alpha: f32) -> Paint<'static> {
        let [r, g, b] = self.ink(ink);
        let mut paint = Paint::default();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        paint.set_color_rgba8(r, g, b, (alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        paint.anti_alias = true;
        paint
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
/// there is none. The pictures are read from `images` and drawn in their place among the lines,
/// as they are on the canvas.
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
    if !palette.transparent {
        pixmap.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
    }
    let transform = Transform::from_translate(-min[0], -min[1]).post_scale(scale, scale);
    let face = font.and_then(|bytes| Face::parse(bytes, 0).ok());
    let mut text_skipped = false;
    let mut images_skipped = 0;
    for element in &drawing.elements {
        let wants_text = matches!(element.shape, Shape::Text { .. }) || !element.label.is_empty();
        text_skipped |= wants_text && face.is_none();
        if element.is_image() {
            if !draw_image(&mut pixmap, element, images, transform, scale) {
                images_skipped += 1;
            }
        } else {
            draw(&mut pixmap, element, face.as_ref(), palette, transform);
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

/// A path of the pieces `segs` are made of.
fn build(segs: &[Seg]) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for seg in segs {
        match *seg {
            Seg::Move(p) => builder.move_to(p[0], p[1]),
            Seg::Line(p) => builder.line_to(p[0], p[1]),
            Seg::Cubic(a, b, p) => builder.cubic_to(a[0], a[1], b[0], b[1], p[0], p[1]),
            Seg::Close => builder.close(),
        }
    }
    builder.finish()
}

/// What an element is drawn into: the picture, the transform from the canvas to it and the
/// font its text is set in.
struct Canvas<'a> {
    pixmap: &'a mut Pixmap,
    transform: Transform,
    face: Option<&'a Face<'a>>,
}

fn draw(
    pixmap: &mut Pixmap,
    element: &Element,
    face: Option<&Face<'_>>,
    palette: &Palette,
    transform: Transform,
) {
    let parts = element.parts();
    let opacity = element.opacity;
    let stroke_of = |width: f32, dash: Option<[f32; 2]>| Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash: dash.and_then(|pattern| StrokeDash::new(pattern.to_vec(), 0.0)),
        ..Stroke::default()
    };
    let ink = palette.paint(element.ink, opacity);
    if let Some(path) = build(&parts.tint) {
        let tint = palette.paint(element.fill_ink, TINT_ALPHA * opacity);
        pixmap.fill_path(&path, &tint, FillRule::Winding, transform, None);
    }
    if let Some(path) = build(&parts.hatch) {
        let paint = palette.paint(element.fill_ink, opacity);
        pixmap.stroke_path(
            &path,
            &paint,
            &stroke_of(HATCH_WIDTH, None),
            transform,
            None,
        );
    }
    if let Some(path) = build(&parts.line) {
        let pattern = element.dash.pattern(element.width);
        pixmap.stroke_path(
            &path,
            &ink,
            &stroke_of(element.width, pattern),
            transform,
            None,
        );
    }
    if let Some(path) = build(&parts.solid) {
        pixmap.fill_path(&path, &ink, FillRule::Winding, transform, None);
    }
    let Some(face) = face else { return };
    let mut canvas = Canvas {
        pixmap,
        transform,
        face: Some(face),
    };
    match &element.shape {
        Shape::Text { at, text, size } => canvas.fill_text(text, *at, *size, false, &ink),
        _ if !element.label.is_empty() => {
            if let Some(middle) = element.middle() {
                let label = plain_text(&element.label);
                let extent = text_extent(&label, element.label_size);
                let at = [middle[0] - extent[0] / 2.0, middle[1] - extent[1] / 2.0];
                canvas.fill_text(&label, at, element.label_size, true, &ink);
            }
        }
        _ => {}
    }
}

impl Canvas<'_> {
    /// Fills the lines of `text` set at `size`, the first with its box's top left at `at`, each
    /// line at the left or in the middle of the widest.
    fn fill_text(
        &mut self,
        text: &str,
        at: [f32; 2],
        size: f32,
        centered: bool,
        paint: &Paint<'_>,
    ) {
        let Some(face) = self.face else { return };
        for (line, origin) in text_lines(text, at, size, centered) {
            if let Some(path) = text_path(face, &line, origin, size) {
                self.pixmap
                    .fill_path(&path, paint, FillRule::Winding, self.transform, None);
            }
        }
    }
}

/// The lines of `text` as they are written in the picture, each with its box's top left. The
/// picture has no chips, so a reference in a line is written as the label its chip shows.
fn text_lines(text: &str, at: [f32; 2], size: f32, centered: bool) -> Vec<(String, [f32; 2])> {
    let text = plain_text(text);
    let widest = text_extent(&text, size)[0];
    text.lines()
        .enumerate()
        .map(|(row, line)| {
            #[allow(clippy::cast_precision_loss)]
            let top = at[1] + row as f32 * size * LINE_HEIGHT;
            let left = if centered {
                at[0] + (widest - text_extent(line, size)[0]) / 2.0
            } else {
                at[0]
            };
            (line.to_owned(), [left, top])
        })
        .collect()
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
    use crate::drawing::{Board, Fill, Place, Style};

    const PALETTE: Palette = Palette {
        background: [255, 255, 255],
        inks: [
            [0, 0, 0],
            [128, 128, 128],
            [255, 0, 0],
            [255, 160, 0],
            [0, 160, 0],
            [0, 160, 160],
            [0, 0, 255],
            [140, 0, 255],
        ],
        transparent: false,
    };

    fn style(ink: Ink, width: f32) -> Style {
        Style {
            ink,
            width,
            ..Style::default()
        }
    }

    fn board() -> Board {
        let mut board = Board::new("t");
        board.add(
            Shape::rect([0.0, 0.0], [100.0, 60.0]).expect("big"),
            &style(Ink::Red, 4.0),
        );
        board.add(
            Shape::Stroke {
                points: vec![[0.0, 0.0], [50.0, 30.0], [100.0, 0.0]],
            },
            &style(Ink::Blue, 3.0),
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
    fn a_transparent_export_has_no_background() {
        let palette = Palette {
            transparent: true,
            ..PALETTE
        };
        let picture = decode(
            &export_png(&board().saved(), &palette, None, 1.0, None)
                .expect("exports")
                .png,
        );
        assert_eq!(picture.pixel(1, 1).expect("in range").alpha(), 0);
        assert!(picture.pixel(60, 24).expect("in range").alpha() > 200);
    }

    #[test]
    fn a_solid_fill_tints_the_inside_and_a_dashed_line_has_gaps() {
        let mut board = Board::new("t");
        board.add(
            Shape::rect([0.0, 0.0], [200.0, 100.0]).expect("big"),
            &Style {
                fill: Fill::Solid,
                fill_ink: Ink::Red,
                ..style(Ink::Ink, 2.0)
            },
        );
        let picture = decode(
            &export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .png,
        );
        let inside = picture.pixel(24 + 100, 24 + 50).expect("in range");
        assert!(
            inside.red() > 200 && inside.green() > 150 && inside.green() < 250,
            "a tint of red, not white and not red: {inside:?}"
        );
        let mut board = Board::new("t");
        board.add(
            Shape::arrow([0.0, 0.0], [300.0, 0.0]).expect("long"),
            &Style {
                dash: crate::drawing::Dash::Dashed,
                end_head: crate::drawing::Head::None,
                ..style(Ink::Ink, 3.0)
            },
        );
        let picture = decode(
            &export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .png,
        );
        let row: Vec<bool> = (30..300)
            .map(|x| picture.pixel(x, 39).is_some_and(|p| p.red() < 128))
            .collect();
        assert!(
            row.contains(&true) && row.contains(&false),
            "dashes and gaps"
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
            Shape::text([10.0, 10.0], "hi", 20.0).expect("not blank"),
            &style(Ink::Ink, 2.0),
        );
        assert!(
            export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .text_skipped
        );
    }

    #[test]
    fn a_label_without_a_font_is_reported_as_left_out_too() {
        let mut board = Board::new("t");
        let key = board
            .add(
                Shape::rect([0.0, 0.0], [100.0, 60.0]).expect("big"),
                &style(Ink::Ink, 2.0),
            )
            .key;
        assert!(
            !export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .text_skipped
        );
        board.set_label(key, "hello");
        assert!(
            export_png(&board.saved(), &PALETTE, None, 1.0, None)
                .expect("exports")
                .text_skipped
        );
    }

    /// A reference to line 12 of `src/main.rs`, as a text holds it.
    fn chip() -> String {
        crate::FileRef::new(None, "src/main.rs", Some(12), "").markdown()
    }

    #[test]
    fn a_reference_in_a_text_is_written_as_the_label_of_its_chip() {
        let text = format!("see {} now", chip());
        let lines = text_lines(&text, [0.0; 2], 20.0, false);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, "see main.rs:12 now");
    }

    #[test]
    fn the_lines_of_a_text_with_references_are_centered_on_what_is_written() {
        let text = format!(
            "{}
ab",
            chip()
        );
        let lines = text_lines(&text, [0.0; 2], 20.0, true);
        assert_eq!(lines[0].0, "main.rs:12");
        assert_eq!(lines[1].0, "ab");
        // The short line is centered under the label, not under the room a chip would take.
        let widest = text_extent("main.rs:12", 20.0)[0];
        let short = text_extent("ab", 20.0)[0];
        assert!(((lines[1].1[0]) - (widest - short) / 2.0).abs() < 1e-3);
        assert!(lines[1].1[1] > lines[0].1[1]);
    }

    #[test]
    fn a_huge_drawing_is_scaled_down_to_fit() {
        let mut board = Board::new("t");
        board.add(
            Shape::rect([0.0, 0.0], [20000.0, 100.0]).expect("big"),
            &style(Ink::Ink, 2.0),
        );
        let picture = decode(
            &export_png(&board.saved(), &PALETTE, None, 4.0, None)
                .expect("exports")
                .png,
        );
        assert!(picture.width() <= 8193);
    }

    /// A drawing of a red picture 100 by 100, and the folder of its pictures.
    fn with_picture() -> (tempfile::TempDir, ImageStore, Board) {
        let dir = tempfile::tempdir().expect("a folder");
        let store = ImageStore::new(dir.path().join("d.images"));
        let mut red = Pixmap::new(8, 8).expect("a pixmap");
        red.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let added = store
            .add(&red.encode_png().expect("encodes"))
            .expect("added");
        let mut board = Board::new("t");
        board.add_element(
            Element::new(
                50,
                Shape::image([0.0, 0.0], [100.0, 100.0], &added.file),
                &Style::default(),
            ),
            Place::Bottom,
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
    fn elements_are_drawn_in_the_order_of_the_stack() {
        let (_dir, store, mut board) = with_picture();
        let line = board.add(
            Shape::Stroke {
                points: vec![[0.0, 50.0], [100.0, 50.0]],
            },
            &style(Ink::Blue, 10.0),
        );
        let on_line = |board: &Board| {
            let picture = decode(
                &export_png(&board.saved(), &PALETTE, None, 1.0, Some(&store))
                    .expect("exports")
                    .png,
            );
            picture
                .pixel(picture.width() / 2, picture.height() / 2)
                .expect("in range")
        };
        let above = on_line(&board);
        assert!(above.blue() > 200 && above.red() < 60, "the line is on top");
        board.reorder(&[line.key], crate::drawing::Order::Back);
        let below = on_line(&board);
        assert!(
            below.red() > 200 && below.blue() < 60,
            "the picture is on top now"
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
            &style(Ink::Ink, 12.0),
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
