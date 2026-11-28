//! How much room the views of the sidebar have, which the window sets as the sidebar is
//! dragged wider or narrower and the views read as they draw their rows.
//!
//! A row gives up what is secondary, such as the folder of a file or the buttons beyond the
//! one that matters, before its name is cut off to a few letters.

use gpui_kit::{App, Global};

/// The width, at a zoom of one, under which a sidebar is narrow.
pub const NARROW_BELOW: f32 = 240.0;

/// The width, at a zoom of one, from which a sidebar has room for every button of a row beside
/// its name.
pub const ROOMY_FROM: f32 = 300.0;

/// How wide the sidebar is, at a zoom of one.
struct Width(f32);

impl Global for Width {}

/// Tells the views that the sidebar is `width` wide, at a zoom of one.
pub fn set_width(width: f32, cx: &mut App) {
    if cx
        .try_global::<Width>()
        .is_none_or(|known| (known.0 - width).abs() > f32::EPSILON)
    {
        cx.set_global(Width(width));
    }
}

/// Whether the sidebar is too narrow for the rows to show more than they must.
#[must_use]
pub fn is_narrow(cx: &App) -> bool {
    cx.try_global::<Width>()
        .is_some_and(|width| narrow(width.0))
}

/// Whether the sidebar is wide enough for a row to show all of its buttons beside its name. The
/// views that have more buttons than a row of the usual width has room for show the first and the
/// menu until then.
#[must_use]
pub fn is_roomy(cx: &App) -> bool {
    cx.try_global::<Width>().is_some_and(|width| roomy(width.0))
}

/// Whether a sidebar `width` wide, at a zoom of one, has room for every button.
fn roomy(width: f32) -> bool {
    width >= ROOMY_FROM
}

/// Whether a sidebar `width` wide, at a zoom of one, is narrow.
fn narrow(width: f32) -> bool {
    width < NARROW_BELOW
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_width_is_not_narrow_and_the_least_is() {
        assert!(!narrow(260.0));
        assert!(!narrow(NARROW_BELOW));
        assert!(narrow(170.0));
        assert!(narrow(NARROW_BELOW - 0.5));
    }

    #[test]
    fn the_default_width_has_no_room_for_every_button() {
        assert!(!roomy(260.0));
        assert!(!roomy(ROOMY_FROM - 0.5));
        assert!(roomy(ROOMY_FROM));
        assert!(roomy(420.0));
    }
}
