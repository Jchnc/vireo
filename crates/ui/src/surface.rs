//! The look of what floats over the window: menus, tips and popups.
//!
//! They all take their fill, edge and shadow from here, so a menu, the tip of a button and a
//! popup of an editor read as one family: a flat popover color, a one pixel border and a soft
//! shadow that is stronger on a dark theme, where it has less to show on.

use gpui_kit::component::dialog::{Dialog, DialogEntrance};
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, BoxShadow, FontWeight, Pixels, Styled, hsla, point, px};

use crate::zoom::zoomed;

/// How big a floating surface is, which decides how round its corners are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// A tip or a small popup, rounded like a control.
    Small,
    /// A menu or a larger popup.
    Large,
}

impl Surface {
    fn radius(self, theme: &Theme) -> Pixels {
        match self {
            Self::Small => theme.radius,
            Self::Large => theme.radius_lg,
        }
    }
}

/// Soft drop shadow, stronger on dark themes where it has less to show on. What floats and is
/// not a popover, such as the label of a drop, takes the same one.
pub fn shadow(dark: bool) -> Vec<BoxShadow> {
    shadow_at(dark, 1.0)
}

/// [`shadow`] showing `strength` of its ink, from none to all of it: what fades in or out, as a
/// toast does, lets its shadow go first so that it is not seen through the translucent card.
pub fn shadow_at(dark: bool, strength: f32) -> Vec<BoxShadow> {
    let (edge, spread) = if dark { (0.30, 0.50) } else { (0.10, 0.16) };
    let strength = strength.clamp(0.0, 1.0);
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, edge * strength),
            offset: point(px(0.0), px(1.0)),
            blur_radius: zoomed(3.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, spread * strength),
            offset: point(px(0.0), zoomed(10.0)),
            blur_radius: zoomed(28.0),
            spread_radius: zoomed(-6.0),
            inset: false,
        },
    ]
}

/// Dresses `element` as a floating surface of the given size: the popover fill and text color,
/// regular weight text whatever the trigger it hangs from is set in, a one pixel border, the
/// corners of the theme and the shared shadow.
pub fn popover<E: Styled>(element: E, theme: &Theme, surface: Surface) -> E {
    element
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .font_weight(FontWeight::NORMAL)
        .border_1()
        .border_color(theme.border)
        .rounded(surface.radius(theme))
        .shadow(shadow(theme.is_dark()))
}

/// Dresses `dialog` as a card over the window, which is a [`Surface::Large`] popover that is
/// `width` wide before the zoom: the popover fill and corners, the border and the shadow of the
/// theme, which the dialog layer takes from [`shadow`] as the other popups do, and no padding
/// of its own, since what a card holds lays itself out. It opens in the middle of the window
/// without a close button, so that Escape and the buttons of its content are the ways out.
pub fn card(dialog: Dialog, width: f32, cx: &App) -> Dialog {
    let theme = cx.theme();
    dialog
        .w(zoomed(width))
        .p_0()
        .bg(theme.popover)
        .rounded(Surface::Large.radius(theme))
        .centered()
        .close_button(false)
        .entrance(DialogEntrance::FadeSlide)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_is_stronger_on_a_dark_theme() {
        let (dark, light) = (shadow(true), shadow(false));
        assert_eq!(dark.len(), light.len());
        assert!(dark[0].color.a > light[0].color.a);
        assert!(dark[1].color.a > light[1].color.a);
    }

    #[test]
    fn a_fading_shadow_shows_part_of_its_ink() {
        let (full, half, none) = (
            shadow_at(true, 1.0),
            shadow_at(true, 0.5),
            shadow_at(true, 0.0),
        );
        assert!((half[0].color.a - full[0].color.a / 2.0).abs() < 1e-6);
        assert!(none.iter().all(|layer| layer.color.a == 0.0));
        assert!((shadow(true)[1].color.a - full[1].color.a).abs() < 1e-6);
    }

    #[test]
    fn the_shadow_falls_below_the_surface() {
        for layer in shadow(false) {
            assert!(layer.offset.y > px(0.0));
            assert!(!layer.inset);
        }
    }
}
