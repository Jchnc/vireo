//! The frame the system draws around a window.
//!
//! Windows 11 draws a thin border along the edge of every window, which an application may
//! give a color of its own. It is the system's own line: one device pixel at every scale,
//! outside of the window's content, and gone while the window fills the screen.

#![allow(unsafe_code)]

/// The border color value that tells the system to use its own again.
#[cfg(windows)]
const SYSTEM_COLOR: u32 = 0xFFFF_FFFF;

/// A color as the system takes it: blue, green and red in the three bytes above the lowest.
#[cfg(any(windows, test))]
fn colorref([red, green, blue]: [u8; 3]) -> u32 {
    u32::from(red) | (u32::from(green) << 8) | (u32::from(blue) << 16)
}

/// Gives the border of the window `window`, which the platform names by a number (the `HWND`),
/// the color `color` as red, green and blue, or the system's own color for `None`. Returns
/// whether the system took it: only Windows 11 draws a border of a color of its own, so
/// anywhere else, and on an older Windows, the caller draws one itself.
#[must_use]
pub fn set_border_color(window: isize, color: Option<[u8; 3]>) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};

        let value = color.map_or(SYSTEM_COLOR, colorref);
        // SAFETY: the pointer is to a `u32` that lives through the call, whose size is given
        // with it; a handle that is no window, or an attribute the system does not know,
        // makes the call fail without touching anything.
        let result = unsafe {
            DwmSetWindowAttribute(
                window as windows_sys::Win32::Foundation::HWND,
                DWMWA_BORDER_COLOR as u32,
                (&raw const value).cast(),
                u32::BITS / 8,
            )
        };
        result >= 0
    }
    #[cfg(not(windows))]
    {
        let _ = (window, color);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_packed_with_red_lowest() {
        assert_eq!(colorref([0x11, 0x22, 0x33]), 0x0033_2211);
        assert_eq!(colorref([0, 0, 0]), 0);
        assert_eq!(colorref([0xff, 0xff, 0xff]), 0x00ff_ffff);
    }

    #[test]
    fn a_handle_that_is_no_window_is_refused() {
        assert!(!set_border_color(0, Some([0x5b, 0x8d, 0xef])));
        assert!(!set_border_color(0, None));
    }
}
