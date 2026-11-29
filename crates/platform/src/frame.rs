//! The frame the system draws around a window.
//!
//! Windows 11 draws a thin border along the edge of every window, which an application may
//! give a color of its own. It is the system's own line: one device pixel at every scale,
//! outside of the window's content, and gone while the window fills the screen.
//!
//! A window can also be made to act as if its screen had another scale, to see how it draws at
//! the 125 percent of a laptop without leaving the screen it is developed on.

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

/// The variable that makes a window act as if its screen were `scale` times the size of a pixel
/// of the interface, such as `1.25` for the 125 percent of a laptop: a way to see how the window
/// draws at a scale the screen it is tried on does not have, without changing the settings of
/// the system.
pub const SCALE_VAR: &str = "VIREO_DEBUG_SCALE";

/// The scale [`SCALE_VAR`] asks for, when it is set to a number from one to four.
#[must_use]
pub fn scale_override() -> Option<f32> {
    parse_scale(std::env::var(SCALE_VAR).ok().as_deref())
}

fn parse_scale(value: Option<&str>) -> Option<f32> {
    value?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|scale| (1.0..=4.0).contains(scale))
}

/// Tells the window `window` (the `HWND`) that the screen it is on has the scale `scale`, as
/// the system does when the window is dragged to a screen of another scale: the window takes
/// the new scale and the size that goes with it. The message cannot be posted, only sent, and
/// the window is busy drawing while this is called, so it is sent from a thread of its own, a
/// moment later, which the window answers between two of its messages. Meant for trying a window
/// at a scale of the screen it is not on; see [`SCALE_VAR`].
pub fn pretend_scale(window: isize, scale: f32) {
    #[cfg(windows)]
    {
        use std::time::Duration;

        /// What the window is given to finish opening in before it is told.
        const SETTLE: Duration = Duration::from_millis(800);
        std::thread::spawn(move || {
            std::thread::sleep(SETTLE);
            send_scale(window, scale);
        });
    }
    #[cfg(not(windows))]
    {
        let _ = (window, scale);
    }
}

/// Sends the window `window` the news that its screen has the scale `scale`, with the rectangle
/// the window then takes as the one it was in, as large as the new scale makes it.
#[cfg(windows)]
fn send_scale(window: isize, scale: f32) -> bool {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SendMessageW, WM_DPICHANGED};

    const BASE_DPI: f32 = 96.0;
    let hwnd = window as HWND;
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: the pointer is to a `RECT` that lives through the call; a handle that is no window
    // makes it fail.
    if unsafe { GetWindowRect(hwnd, &raw mut rect) } == 0 {
        return false;
    }
    // SAFETY: a handle that is no window gives 0.
    let now = unsafe { GetDpiForWindow(hwnd) };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a screen resolution and a window size are small, positive whole numbers"
    )]
    let (dpi, suggested) = {
        let dpi = (BASE_DPI * scale).round() as u32;
        let grow = |length: i32| (length as f32 * dpi as f32 / now.max(1) as f32).round() as i32;
        let suggested = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.left + grow(rect.right - rect.left),
            bottom: rect.top + grow(rect.bottom - rect.top),
        };
        (dpi, suggested)
    };
    // SAFETY: the message is the one the system sends, with the new dpi in both halves of the
    // first parameter and the pointer to the suggested rectangle in the second, which the call
    // returns before the rectangle goes.
    unsafe {
        SendMessageW(
            hwnd,
            WM_DPICHANGED,
            (dpi | (dpi << 16)) as usize,
            (&raw const suggested) as isize,
        );
    }
    true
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
    fn the_debug_scale_is_a_number_from_one_to_four() {
        assert_eq!(parse_scale(Some("1.25")), Some(1.25));
        assert_eq!(parse_scale(Some(" 2 ")), Some(2.0));
        assert_eq!(parse_scale(Some("0.5")), None);
        assert_eq!(parse_scale(Some("5")), None);
        assert_eq!(parse_scale(Some("wide")), None);
        assert_eq!(parse_scale(None), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_handle_that_is_no_window_is_not_given_a_scale() {
        assert!(!send_scale(0, 1.25));
    }

    #[test]
    fn a_handle_that_is_no_window_is_refused() {
        assert!(!set_border_color(0, Some([0x5b, 0x8d, 0xef])));
        assert!(!set_border_color(0, None));
    }
}
