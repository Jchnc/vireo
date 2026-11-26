//! The colors and numbers every control is drawn from.
//!
//! A button, a field, a switch, a checkbox, a segmented choice and an icon button all agree on
//! what rest, hover, press, selection, the keyboard focus and "cannot be used" look like,
//! because they take those looks from here instead of choosing their own:
//!
//! - **Edges** are one pixel. At rest they are the theme's input color; under the pointer they
//!   move a short way toward the text color; with the focus they take the ring color.
//! - **Fills** are quiet. The pointer and a press tint a control with the theme's list colors;
//!   what is chosen is tinted with the accent, never outlined with it.
//! - **Solid** controls, the accent buttons, darken a step under the pointer and one more when
//!   pressed, over an opaque color, so they look the same on any surface.
//! - **Disabled** controls fade by one amount. A solid one goes neutral instead, as a faded
//!   accent only looks like a mistake.

use gpui_kit::component::Theme;
use gpui_kit::{Hsla, hsla};

use crate::motion::mix;

/// How much a disabled control fades.
pub(crate) const DISABLED_OPACITY: f32 = 0.5;

/// How much a button fades while its action runs, which is less than when it cannot be used,
/// as the spinner in it has to be seen.
pub(crate) const BUSY_OPACITY: f32 = 0.85;

/// How far an edge moves toward the text color under the pointer.
const EDGE_HOVER: f32 = 0.3;

/// How much of the pointer fill a quiet field wears at rest.
const QUIET_REST: f32 = 0.6;

/// The accent in the fill of what is chosen, at rest, under the pointer and pressed.
const CHOSEN: [f32; 3] = [0.16, 0.24, 0.32];

/// How far a solid fill darkens under the pointer and when pressed.
const DARKEN: [f32; 2] = [0.10, 0.20];

/// How far a neutral fill is lifted toward the text color, for what cannot be used.
const NEUTRAL_LIFT: f32 = 0.10;

/// A fill at rest, under the pointer and pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shades {
    pub rest: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
}

/// The theme colors a control is drawn from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tone {
    /// What a field is filled with.
    pub surface: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    /// The outline of a control at rest.
    pub edge: Hsla,
    /// The color of the keyboard focus, and of the outline of a field that has it.
    pub ring: Hsla,
    /// The quiet fill under the pointer, and the one a step stronger for a press.
    pub hover: Hsla,
    pub pressed: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub danger: Hsla,
    pub danger_text: Hsla,
}

impl Tone {
    pub(crate) fn of(theme: &Theme) -> Self {
        Self {
            surface: theme.background,
            text: theme.foreground,
            muted: theme.muted_foreground,
            edge: theme.input,
            ring: theme.ring,
            hover: theme.list_hover,
            pressed: theme.list_active,
            accent: theme.primary,
            accent_text: theme.primary_foreground,
            danger: theme.danger,
            danger_text: theme.danger_foreground,
        }
    }

    /// The outline of a control under the pointer.
    pub(crate) fn edge_hover(self) -> Hsla {
        mix(self.edge, self.text, EDGE_HOVER)
    }

    /// The tint of a quiet field at rest: the pointer fill, softened, so that the field reads as
    /// part of the surface it is on and the pointer still moves it a step.
    pub(crate) fn quiet_fill(self) -> Hsla {
        self.hover.opacity(QUIET_REST)
    }

    /// The fills of what is chosen: a tint of the accent, with no outline.
    pub(crate) fn chosen(self) -> Shades {
        let [rest, hover, pressed] = CHOSEN;
        Shades {
            rest: self.accent.opacity(rest),
            hover: self.accent.opacity(hover),
            pressed: self.accent.opacity(pressed),
        }
    }

    /// The fills of a control painted `fill`: the color itself, then darker.
    pub(crate) fn solid(fill: Hsla) -> Shades {
        let black = hsla(0.0, 0.0, 0.0, fill.a);
        let [hover, pressed] = DARKEN;
        Shades {
            rest: fill,
            hover: mix(fill, black, hover),
            pressed: mix(fill, black, pressed),
        }
    }

    /// The fill of a solid control that cannot be used: a step up from the surface.
    pub(crate) fn inert_fill(self) -> Hsla {
        mix(self.surface, self.text, NEUTRAL_LIFT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone() -> Tone {
        Tone {
            surface: hsla(0.0, 0.0, 0.1, 1.0),
            text: hsla(0.0, 0.0, 0.95, 1.0),
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            edge: hsla(0.0, 0.0, 0.3, 1.0),
            ring: hsla(0.6, 0.8, 0.6, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            pressed: hsla(0.0, 0.0, 0.25, 1.0),
            accent: hsla(0.6, 0.8, 0.5, 1.0),
            accent_text: hsla(0.0, 0.0, 1.0, 1.0),
            danger: hsla(0.0, 0.8, 0.5, 1.0),
            danger_text: hsla(0.0, 0.0, 1.0, 1.0),
        }
    }

    #[test]
    fn an_edge_moves_toward_the_text_under_the_pointer() {
        let tone = tone();
        let hover = tone.edge_hover();
        assert!(hover.l > tone.edge.l && hover.l < tone.text.l);
    }

    #[test]
    fn a_quiet_field_rests_on_a_softer_tint_than_the_pointer_gives() {
        let tone = tone();
        assert!(tone.quiet_fill().a < tone.hover.a);
        assert_eq!(tone.quiet_fill().l, tone.hover.l);
    }

    #[test]
    fn what_is_chosen_is_a_tint_that_strengthens() {
        let chosen = tone().chosen();
        assert!(chosen.rest.a < chosen.hover.a && chosen.hover.a < chosen.pressed.a);
        assert!(chosen.pressed.a < 0.5);
    }

    #[test]
    fn a_solid_fill_darkens_in_two_steps_and_stays_opaque() {
        let fill = tone().accent;
        let shades = Tone::solid(fill);
        assert_eq!(shades.rest, fill);
        assert!(shades.hover.l < fill.l && shades.pressed.l < shades.hover.l);
        assert!((shades.pressed.a - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_control_that_cannot_be_used_is_neutral() {
        let tone = tone();
        let fill = tone.inert_fill();
        assert!(fill.s < 0.01);
        assert!(fill.l > tone.surface.l && fill.l < tone.hover.l + 0.1);
    }
}
