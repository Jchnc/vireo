//! The border of the window in its accent color.
//!
//! On Windows 11 the system draws the border along the window's edge, one device pixel wide at
//! every scale and outside of the content, and lets the application pick its color, so the
//! window takes the accent without any of its content moving or being covered. A bold accent
//! asks for a second pixel, which the window draws itself just inside the content. Where the
//! system cannot color its border the window draws all of it, as a line just inside the content.
//! A window that fills the screen has no edges to mark, so there the border gives way to a line
//! along the top, for the bold accent, which is what still tells the window apart. Nothing the
//! window draws takes the pointer or room from the content, so the edges still resize the window.
//!
//! The border dims while the window is not the one in use, as the system's own does.

use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    AnyElement, App, Div, Hsla, IntoElement as _, ParentElement as _, Rgba, Styled as _, Window,
    div, px,
};

use super::Workspace;
use crate::accent::rgb8;

/// How much of the background an inactive window's border takes.
const INACTIVE_MIX: f32 = 0.5;

/// What the system was last asked to draw as the window's border.
#[derive(Debug, Default)]
pub(super) struct Native {
    /// The color the system was last given, none for its own.
    asked: Option<[u8; 3]>,
    /// Whether the system took it.
    taken: bool,
}

impl Native {
    /// Gives the system's border of `window` the color `color` when that is not the one it was
    /// last given, and tells whether the system draws it.
    fn show(&mut self, window: &Window, color: Option<[u8; 3]>) -> bool {
        if color != self.asked {
            self.asked = color;
            self.taken = vireo_ui::native_window(window)
                .is_some_and(|handle| vireo_platform::frame::set_border_color(handle, color));
        }
        color.is_some() && self.taken
    }
}

/// What the window draws of its border, in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Share {
    /// The width of the line just inside the content, all the way around.
    inside: u8,
    /// How far down the top edge of the content the line along it reaches, where that is more
    /// than the rest: the system's own line lies over the first row of the content there.
    top: u8,
}

/// How the border of `width` pixels is shared between the system, which draws one pixel of it
/// when `native` and only while the window has edges, and the window.
fn share(width: u8, native: bool, framed: bool) -> Share {
    if framed {
        let inside = width.saturating_sub(u8::from(native));
        Share {
            inside,
            top: if inside > 0 { width } else { 0 },
        }
    } else {
        // Nothing to mark along the edges, but a line along the top of the bold border.
        Share {
            inside: 0,
            top: if width > 1 { width } else { 0 },
        }
    }
}

/// The color of the border for an accent drawn on `background`: the accent itself, and a quieter
/// one while the window is not the active one.
fn tone(accent: Hsla, background: Hsla, active: bool) -> Hsla {
    if active {
        return accent;
    }
    let (accent, background) = (Rgba::from(accent), Rgba::from(background));
    let mix = |from: f32, to: f32| from + (to - from) * INACTIVE_MIX;
    Rgba {
        r: mix(accent.r, background.r),
        g: mix(accent.g, background.g),
        b: mix(accent.b, background.b),
        a: 1.0,
    }
    .into()
}

impl Workspace {
    /// Colors the border of the window and draws the part of it that the system does not, for the
    /// accent of the window; nothing without one.
    pub(super) fn window_border(&mut self, window: &Window, cx: &App) -> Option<AnyElement> {
        let Some(accent) = self.accent_color(cx) else {
            // Without an accent the border is the system's own again.
            self.border.show(window, None);
            return None;
        };
        let color = tone(accent, cx.theme().background, window.is_window_active());
        let native = self.border.show(window, Some(rgb8(color)));
        let framed = !(window.is_maximized() || window.is_fullscreen());
        let width = self
            .window_settings
            .workbench
            .accent_intensity
            .border_width();
        let share = share(width, native, framed);
        // A device pixel is a fraction of the pixel of the layout at a scale other than one.
        let device_pixel = 1.0 / window.scale_factor();
        let line = |width: u8| px(f32::from(width) * device_pixel);
        let layer = || div().absolute().top_0().left_0().right_0();
        let edge: Option<Div> = (share.inside > 0).then(|| {
            layer()
                .bottom_0()
                .border(line(share.inside))
                .border_color(color)
        });
        let top: Option<Div> =
            (share.top > share.inside).then(|| layer().h(line(share.top)).bg(color));
        let both = div().absolute().size_full().children(edge).children(top);
        Some(both.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vireo_ui::gpui::hsla;

    #[test]
    fn the_system_draws_a_pixel_of_the_border_and_the_window_the_rest() {
        let inside = |width, native| share(width, native, true).inside;
        assert_eq!(inside(1, true), 0);
        assert_eq!(inside(2, true), 1);
        assert_eq!(inside(1, false), 1);
        assert_eq!(inside(2, false), 2);
    }

    #[test]
    fn the_top_edge_is_deeper_by_the_line_the_system_lays_over_it() {
        // The system's line covers the first row at the top, so the window's own starts below.
        assert_eq!(share(2, true, true), Share { inside: 1, top: 2 });
        // Without the system's line the border is the same on all four sides.
        assert_eq!(share(2, false, true), Share { inside: 2, top: 2 });
        // And a hairline the system draws alone needs nothing of the window.
        assert_eq!(share(1, true, true), Share { inside: 0, top: 0 });
    }

    #[test]
    fn a_window_that_fills_the_screen_keeps_a_line_along_its_top_when_the_border_is_bold() {
        for native in [false, true] {
            assert_eq!(share(2, native, false), Share { inside: 0, top: 2 });
            assert_eq!(share(1, native, false), Share { inside: 0, top: 0 });
        }
    }

    #[test]
    fn the_border_of_the_window_in_use_is_the_accent() {
        let (accent, background) = (hsla(0.6, 0.6, 0.6, 1.0), hsla(0.0, 0.0, 0.1, 1.0));
        assert_eq!(tone(accent, background, true), accent);
    }

    #[test]
    fn the_border_of_a_window_not_in_use_sits_between_the_accent_and_the_background() {
        let accent = hsla(0.6, 0.6, 0.64, 1.0);
        for background in [hsla(0.0, 0.0, 0.1, 1.0), hsla(0.0, 0.0, 0.98, 1.0)] {
            let dimmed = Rgba::from(tone(accent, background, false));
            let (accent, background) = (Rgba::from(accent), Rgba::from(background));
            for (dimmed, accent, background) in [
                (dimmed.r, accent.r, background.r),
                (dimmed.g, accent.g, background.g),
                (dimmed.b, accent.b, background.b),
            ] {
                let want = accent + (background - accent) * INACTIVE_MIX;
                assert!((dimmed - want).abs() < 1e-4, "{dimmed} for {want}");
            }
        }
    }
}
