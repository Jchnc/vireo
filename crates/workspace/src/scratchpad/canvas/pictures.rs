//! The pictures of a drawing: what is known of each, and painting one over its box.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use image::{Frame as TextureFrame, RgbaImage};
use vireo_scratchpad::{Decoded, LINE_HEIGHT, Pt};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, BorderStyle, Bounds, Corners, Edges, Hsla, RenderImage, Window, point, px, quad,
};

use super::Frame;
use super::text::{Align, Block, paint_lines};

/// How many pictures keep a texture beyond those on the canvas, before the others are let go.
const TEXTURES: usize = 24;

/// What is known of a picture: being read, ready to paint, or not readable.
pub(in crate::scratchpad) enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

/// The textures of the pictures of one drawing, made once from the shrunk picture, by the name
/// of its file.
#[derive(Default)]
pub(in crate::scratchpad) struct Pictures {
    slots: HashMap<String, Slot>,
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

    /// Paints the picture `file` over the box `min`–`max`, or what stands in for it while it is
    /// read or when it cannot be.
    pub(super) fn paint(
        &self,
        window: &mut Window,
        cx: &mut App,
        file: &str,
        (min, max): (Pt, Pt),
        frame: Frame,
    ) {
        let theme = cx.theme().clone();
        let bounds = Bounds::from_corners(frame.to_window(min), frame.to_window(max));
        match self.slots.get(file) {
            Some(Slot::Ready(image)) => {
                let _ = window.paint_image(
                    bounds,
                    bounds,
                    Corners::default(),
                    Arc::clone(image),
                    0,
                    false,
                );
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
    let picture = RgbaImage::from_raw(decoded.width, decoded.height, bytes)?;
    Some(RenderImage::new(vec![TextureFrame::new(picture)]))
}
