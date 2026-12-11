//! A picture turned. A window draws a picture over an upright box, so one that is turned is made
//! into a bigger picture, the box that holds it as it is turned, with the corners left clear.

use tiny_skia::{ColorU8, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::drawing::Frame;

/// The most pixels a side of a turned picture has.
const MOST_SIDE: f32 = 4096.0;

/// A picture that was turned, as the pixels of the box around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turned {
    /// The width of `bgra`, in pixels.
    pub width: u32,
    /// The height of `bgra`, in pixels.
    pub height: u32,
    /// The pixels, four bytes each, in rows from the top, blue first, not premultiplied.
    pub bgra: Vec<u8>,
}

/// Turns the picture of `size` pixels in `bgra`, which is stretched over `frame` as it is
/// turned, into the picture of the box that holds `frame`, at `scale` pixels to a canvas unit.
/// The picture may be made smaller than that for it not to be too big. `None` when there is
/// nothing to make: the picture or the frame is empty.
pub fn turn_picture(bgra: &[u8], size: (u32, u32), frame: &Frame, scale: f32) -> Option<Turned> {
    let (width, height) = size;
    if width == 0 || height == 0 || bgra.len() < width as usize * height as usize * 4 {
        return None;
    }
    let (min, max) = frame.bounds();
    let reach = [max[0] - min[0], max[1] - min[1]];
    // No floor under the scale: one would let a frame that is wide enough make a picture past the
    // most side, which is a picture that cannot be allocated.
    let scale = scale.min(MOST_SIDE / reach[0].max(reach[1]));
    if scale.is_nan() || scale <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (out_width, out_height) = (
        ((reach[0] * scale).ceil() as u32).max(1),
        ((reach[1] * scale).ceil() as u32).max(1),
    );
    let mut source = Pixmap::new(width, height)?;
    for (pixel, [b, g, r, a]) in source.pixels_mut().iter_mut().zip(bgra.as_chunks::<4>().0) {
        *pixel = ColorU8::from_rgba(*r, *g, *b, *a).premultiply();
    }
    let mut out = Pixmap::new(out_width, out_height)?;
    #[allow(clippy::cast_precision_loss)]
    let into_box = Transform::from_scale(
        2.0 * frame.half[0] / width as f32,
        2.0 * frame.half[1] / height as f32,
    )
    .post_translate(-frame.half[0], -frame.half[1])
    .post_rotate(frame.angle.to_degrees())
    .post_translate(reach[0] / 2.0, reach[1] / 2.0)
    .post_scale(scale, scale);
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(0, 0, source.as_ref(), &paint, into_box, None);
    let mut bytes = Vec::with_capacity(out.pixels().len() * 4);
    for pixel in out.pixels() {
        let straight = pixel.demultiply();
        bytes.extend([
            straight.blue(),
            straight.green(),
            straight.red(),
            straight.alpha(),
        ]);
    }
    Some(Turned {
        width: out_width,
        height: out_height,
        bgra: bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of two pixels side by side, red then blue, opaque, as the bytes of `bgra`.
    fn two() -> Vec<u8> {
        vec![0, 0, 255, 255, 255, 0, 0, 255]
    }

    fn pixel(turned: &Turned, x: u32, y: u32) -> [u8; 4] {
        let at = (y * turned.width + x) as usize * 4;
        turned.bgra[at..at + 4].try_into().expect("four bytes")
    }

    #[test]
    fn a_picture_that_is_not_turned_keeps_its_pixels() {
        let frame = Frame::upright([0.0, 0.0], [2.0, 1.0]);
        let turned = turn_picture(&two(), (2, 1), &frame, 1.0).expect("made");
        assert_eq!((turned.width, turned.height), (2, 1));
        assert_eq!(pixel(&turned, 0, 0), [0, 0, 255, 255], "red, blue first");
        assert_eq!(pixel(&turned, 1, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn a_picture_turned_a_quarter_stands_on_end_and_the_red_goes_to_the_top() {
        let frame = Frame::upright([0.0, 0.0], [20.0, 10.0]).turned(std::f32::consts::FRAC_PI_2);
        let turned = turn_picture(&two(), (2, 1), &frame, 1.0).expect("made");
        assert_eq!((turned.width, turned.height), (10, 20));
        // Clockwise, the left of the picture goes to the top.
        assert_eq!(pixel(&turned, 5, 3), [0, 0, 255, 255]);
        assert_eq!(pixel(&turned, 5, 16), [255, 0, 0, 255]);
    }

    #[test]
    fn the_corners_of_a_turned_picture_are_clear() {
        let frame = Frame::upright([0.0, 0.0], [40.0, 40.0]).turned(std::f32::consts::FRAC_PI_4);
        let turned = turn_picture(&two(), (2, 1), &frame, 1.0).expect("made");
        assert_eq!(pixel(&turned, 0, 0)[3], 0);
        assert_eq!(pixel(&turned, turned.width - 1, 0)[3], 0);
        assert_ne!(pixel(&turned, turned.width / 2, turned.height / 2)[3], 0);
    }

    #[test]
    fn nothing_is_made_of_an_empty_picture_and_a_huge_one_is_kept_in_bounds() {
        let frame = Frame::upright([0.0, 0.0], [20.0, 10.0]);
        assert_eq!(turn_picture(&[], (0, 0), &frame, 1.0), None);
        assert_eq!(
            turn_picture(&[0; 4], (2, 1), &frame, 1.0),
            None,
            "too few bytes"
        );
        let turned = turn_picture(&two(), (2, 1), &frame, 1_000_000.0).expect("made");
        assert!(turned.width <= 4096 && turned.height <= 4096);
    }

    #[test]
    fn a_frame_too_wide_to_count_is_kept_in_bounds() {
        let wide = Frame::upright([0.0, 0.0], [1.0e15, 1.0e15]).turned(0.3);
        let turned = turn_picture(&two(), (2, 1), &wide, 1.0).expect("made");
        assert!(turned.width <= 4096 && turned.height <= 4096);
        let endless = Frame::upright([0.0, 0.0], [f32::INFINITY, 10.0]);
        if let Some(turned) = turn_picture(&two(), (2, 1), &endless, 1.0) {
            assert!(turned.width <= 4096 && turned.height <= 4096);
        }
    }
}
