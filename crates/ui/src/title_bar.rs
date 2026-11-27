//! Controls in the title bar.
//!
//! The title bar is one big drag region: the window manager moves the window from any
//! point of it that does not take the pointer. On Windows the region is answered to the
//! system as the caption, and the system keeps every press on the caption for itself, so a
//! button drawn on the bar never sees its click. A control tells the bar that it takes the
//! pointer with [`TitleBarControl::in_title_bar`].
//!
//! The bar is as tall as the menus and buttons in it need at the zoom: [`height`] gives it, so
//! that what hangs under the bar (the toasts, the pickers) keeps clear of it at every zoom.

use gpui_kit::{InteractiveElement, MouseButton, Pixels, Window};

use crate::zoom::zoomed;

/// How tall the title bar is before the zoom.
pub const HEIGHT: f32 = 34.0;

/// The height of the title bar at the zoom now.
pub fn height() -> Pixels {
    zoomed(HEIGHT)
}

/// What every element placed in the title bar that reacts to the pointer needs.
pub trait TitleBarControl: InteractiveElement + Sized {
    /// Takes the pointer from the bar behind it: the area stops being a place to grab the
    /// window by, and a press on it is no start of a window move.
    #[must_use]
    fn in_title_bar(self) -> Self {
        self.occlude()
            .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _| {
                window.prevent_default();
            })
    }
}

impl<T: InteractiveElement> TitleBarControl for T {}
