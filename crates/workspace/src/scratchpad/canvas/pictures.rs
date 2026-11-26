//! The pictures of a drawing: what is known of each, and painting one over its box.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use image::{Frame as TextureFrame, RgbaImage};
use vireo_scratchpad::{Decoded, Frame as Oriented, LINE_HEIGHT, turn_picture};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, RenderImage, Window, point, px, quad,
};

use super::Frame;
use super::text::{Align, Block, paint_lines};

/// How many pictures keep a texture beyond those on the canvas, before the others are let go.
const TEXTURES: usize = 24;
/// How many turned pictures are kept at the most: dragging the handle that turns one makes a
/// new one on every frame, which the next frames do not ask for again.
const TURNED: usize = 12;

/// What is known of a picture: being read, ready to paint, or not readable.
pub(in crate::scratchpad) enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

/// What tells one turned picture from another: its file, how it is turned, how big its box is
/// and at which scale it was made.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TurnKey {
    file: String,
    /// The turn in thousandths of a radian.
    angle: i32,
    /// The half sides of the box, in tenths of a canvas unit.
    half: (u32, u32),
    /// The scale, in thousandths.
    scale: u32,
}

/// The textures of the pictures of one drawing, made once from the shrunk picture, by the name
/// of its file, and those of the pictures that are turned, which are made as they are needed.
#[derive(Default)]
pub(in crate::scratchpad) struct Pictures {
    slots: HashMap<String, Slot>,
    turned: RefCell<HashMap<TurnKey, Arc<RenderImage>>>,
}

impl Pictures {
    /// Notes that `file` is being read, and reports whether it was not known: it is for the
    /// caller to read then.
    pub(in crate::scratchpad) fn begin(&mut self, file: &str) -> bool {
        if self.slots.contains_key(file) {
            return false;
        }
        self.slots.insert(file.to_owned(), Slot::Loading);
        true
    }

    /// Keeps what became of `file`.
    pub(in crate::scratchpad) fn finish(&mut self, file: &str, slot: Slot) {
        self.slots.insert(file.to_owned(), slot);
    }

    /// Lets go of the textures of pictures no longer on the canvas, once there are enough of
    /// them to matter. A picture back after an undo is read again.
    pub(super) fn sweep(&mut self, window: &mut Window, on_canvas: &HashSet<&str>) {
        if self.slots.len() <= on_canvas.len() + TEXTURES {
            return;
        }
        self.slots.retain(|file, slot| {
            let keep = on_canvas.contains(file.as_str());
            if !keep && let Slot::Ready(image) = slot {
                let _ = window.drop_image(Arc::clone(image));
            }
            keep
        });
    }

    /// The texture of `image` turned to fill `shape`, made once for each turn and size.
    fn turned_to(
        &self,
        window: &mut Window,
        file: &str,
        image: &RenderImage,
        shape: &Oriented,
        scale: f32,
    ) -> Option<Arc<RenderImage>> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let key = TurnKey {
            file: file.to_owned(),
            angle: (shape.angle * 1000.0).round() as i32,
            half: (
                (shape.half[0] * 10.0).round() as u32,
                (shape.half[1] * 10.0).round() as u32,
            ),
            scale: (scale * 1000.0).round() as u32,
        };
        if let Some(made) = self.turned.borrow().get(&key) {
            return Some(Arc::clone(made));
        }
        let size = image.size(0);
        #[allow(clippy::cast_sign_loss)]
        let picture = turn_picture(
            image.as_bytes(0)?,
            (size.width.0 as u32, size.height.0 as u32),
            shape,
            scale,
        )?;
        let texture = Arc::new(texture_of_bgra(
            picture.width,
            picture.height,
            picture.bgra,
        )?);
        let mut kept = self.turned.borrow_mut();
        if kept.len() >= TURNED {
            for (_, old) in kept.drain() {
                let _ = window.drop_image(old);
            }
        }
        kept.insert(key, Arc::clone(&texture));
        Some(texture)
    }

    /// Paints the picture `file` over the box `shape`, turned as it is, or what stands in for
    /// it while it is read or when it cannot be.
    pub(super) fn paint(
        &self,
        window: &mut Window,
        cx: &mut App,
        file: &str,
        shape: &Oriented,
        frame: Frame,
    ) {
        let theme = cx.theme().clone();
        let (low, high) = shape.bounds();
        let around = Bounds::from_corners(frame.to_window(low), frame.to_window(high));
        let bounds = Bounds::from_corners(
            frame.to_window([
                shape.center[0] - shape.half[0],
                shape.center[1] - shape.half[1],
            ]),
            frame.to_window([
                shape.center[0] + shape.half[0],
                shape.center[1] + shape.half[1],
            ]),
        );
        match self.slots.get(file) {
            Some(Slot::Ready(image)) if shape.angle.abs() < 1e-4 => {
                let _ = window.paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    Arc::clone(image),
                    0,
                    false,
                );
            }
            Some(Slot::Ready(image)) => {
                let scale = frame.zoom * window.scale_factor();
                if let Some(turned) = self.turned_to(window, file, image, shape, scale) {
                    let _ =
                        window.paint_image(around, around, Corners::default(), turned, 0, false);
                }
            }
            Some(Slot::Loading) | None => {
                window.paint_quad(quad(
                    bounds,
                    Corners::default(),
                    theme.list_hover,
                    Edges::default(),
                    Hsla::transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            Some(Slot::Failed) => {
                window.paint_quad(quad(
                    bounds,
                    Corners::default(),
                    theme.list_hover,
                    Edges::all(px(1.0)),
                    theme.border,
                    BorderStyle::Solid,
                ));
                if bounds.size.width >= px(120.0) && bounds.size.height >= px(24.0) {
                    let origin = point(
                        bounds.origin.x,
                        bounds.origin.y + (bounds.size.height - px(12.0 * LINE_HEIGHT)) / 2.0,
                    );
                    let block = Block {
                        text: "Picture not found",
                        at: origin,
                        size: px(12.0),
                        width: bounds.size.width,
                        align: Align::Center,
                        color: theme.muted_foreground,
                    };
                    paint_lines(window, cx, &block);
                }
            }
        }
    }
}

/// A texture for a decoded picture: the bytes are laid out blue first, as the renderer reads
/// them.
pub(in crate::scratchpad) fn texture_of(decoded: Decoded) -> Option<RenderImage> {
    let mut bytes = decoded.rgba;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    texture_of_bgra(decoded.width, decoded.height, bytes)
}

/// A texture of pixels that are laid out blue first already.
fn texture_of_bgra(width: u32, height: u32, bytes: Vec<u8>) -> Option<RenderImage> {
    let picture = RgbaImage::from_raw(width, height, bytes)?;
    Some(RenderImage::new(vec![TextureFrame::new(picture)]))
}
