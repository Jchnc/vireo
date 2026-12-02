//! The picture of the page: what the offscreen window shows, read each time it is drawn.
//!
//! GTK announces that a window was drawn into with its `damage-event`, which is the one way to hear
//! of it that is not a timer. The picture is copied out at once, since the window draws over it
//! again, and handed to the interface's thread, which is told that there is one.

use std::ffi::c_int;
use std::sync::atomic::Ordering;

use super::api::{Api, Ptr};
use super::page::Page;
use crate::engine::{Event, Frame};

/// A page was drawn: keeps its picture for the interface, and tells it so.
///
/// # Safety
/// Called by GTK with the window's live widget, and the page `connect!` gave it.
pub(super) unsafe extern "C" fn on_damage(window: Ptr, _: Ptr, data: Ptr) -> c_int {
    // SAFETY: as the caller promises.
    let page = unsafe { super::page::page_of(data) };
    let start = std::time::Instant::now();
    let frame = read(super::page::api(), window);
    let new = frame.as_ref().is_some_and(|frame| changed(page, frame));
    tracing::trace!("web frame: read in {:?}, new: {new}", start.elapsed());
    if let Some(frame) = frame.filter(|_| new) {
        *page
            .picture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(frame);
        announce(page);
    }
    // The signal is handled, and nothing else is to be done with it.
    1
}

/// Whether `frame` shows something other than the last picture that was handed over. A page that
/// is drawn again as it was, which `WebKit` does while a page waits, is not worth the interface
/// painting again, and a window that is not painted does not wake up.
fn changed(page: &Page, frame: &Frame) -> bool {
    let mut before = page
        .previous
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if *before == frame.bgra {
        return false;
    }
    before.clone_from(&frame.bgra);
    true
}

/// Tells the interface that there is a picture to take, unless it has been told already.
fn announce(page: &Page) {
    if !page.announced.swap(true, Ordering::AcqRel) {
        page.send(Event::Frame);
    }
}

/// Copies what the window shows, as a picture of tightly packed pixels.
fn read(api: &Api, window: Ptr) -> Option<Frame> {
    // SAFETY: a live offscreen window on the GTK thread. The window's surface is cairo's, which is
    // an image or the X server's pixmap; mapped, it is an image that stays valid until it is
    // unmapped, which happens before the function ends.
    unsafe {
        let surface = (api.offscreen_surface)(window);
        if surface.is_null() {
            return None;
        }
        (api.surface_flush)(surface);
        let image = (api.surface_map)(surface, std::ptr::null_mut());
        if image.is_null() {
            return None;
        }
        let frame = copy(api, image);
        (api.surface_unmap)(surface, image);
        frame
    }
}

/// Copies the pixels of a cairo image, a row at a time as its stride may be wider than the row.
///
/// # Safety
/// `image` is a live cairo image surface of the format `ARGB32`, which is blue, green, red and
/// alpha in memory on the little-endian systems this runs on.
unsafe fn copy(api: &Api, image: Ptr) -> Option<Frame> {
    // SAFETY: as the caller promises.
    let (width, height, stride, data) = unsafe {
        (
            usize::try_from((api.surface_width)(image)).ok()?,
            usize::try_from((api.surface_height)(image)).ok()?,
            usize::try_from((api.surface_stride)(image)).ok()?,
            (api.surface_data)(image),
        )
    };
    let row = width * 4;
    if data.is_null() || width == 0 || height == 0 || stride < row {
        return None;
    }
    // SAFETY: the surface holds `height` rows of `stride` bytes, of which the first `row` are
    // pixels, and nothing draws into it while this runs.
    let source = unsafe { std::slice::from_raw_parts(data, stride * (height - 1) + row) };
    let bgra = if stride == row {
        source.to_vec()
    } else {
        let mut bgra = Vec::with_capacity(row * height);
        for line in source.chunks(stride) {
            bgra.extend_from_slice(&line[..row]);
        }
        bgra
    };
    Some(Frame {
        width: u32::try_from(width).ok()?,
        height: u32::try_from(height).ok()?,
        bgra,
    })
}
