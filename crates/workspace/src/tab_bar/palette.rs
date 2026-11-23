//! How the colors of tab groups look.

use vireo_ui::gpui::{Hsla, hsla};

use crate::group::TabGroupColor;

/// The ink on labels and ticks over the lightest colors.
const DARK_INK: Hsla = hsla(0.0, 0.0, 0.07, 1.0);

/// The ink over the darkest.
const LIGHT_INK: Hsla = hsla(0.0, 0.0, 1.0, 1.0);

/// A color as its hue, with the saturation and lightness it takes on a dark
/// and on a light theme: brighter against dark surfaces, deeper against
/// light ones, so each stays clear of the tab strip in both.
struct Tone {
    hue: f32,
    dark: (f32, f32),
    light: (f32, f32),
}

const fn tone(hue: f32, dark: (f32, f32), light: (f32, f32)) -> Tone {
    Tone { hue, dark, light }
}

fn tone_of(color: TabGroupColor) -> Tone {
    match color {
        TabGroupColor::Blue => tone(0.60, (0.78, 0.64), (0.72, 0.48)),
        TabGroupColor::Cyan => tone(0.51, (0.70, 0.52), (0.85, 0.34)),
        TabGroupColor::Green => tone(0.38, (0.52, 0.52), (0.65, 0.31)),
        TabGroupColor::Yellow => tone(0.12, (0.85, 0.58), (0.92, 0.40)),
        TabGroupColor::Orange => tone(0.07, (0.88, 0.60), (0.88, 0.46)),
        TabGroupColor::Red => tone(0.995, (0.82, 0.65), (0.74, 0.50)),
        TabGroupColor::Pink => tone(0.91, (0.72, 0.70), (0.68, 0.48)),
        TabGroupColor::Purple => tone(0.75, (0.66, 0.72), (0.58, 0.50)),
    }
}

/// The color of a tab group on a dark or light theme.
pub(super) fn color(color: TabGroupColor, dark: bool) -> Hsla {
    let tone = tone_of(color);
    let (saturation, lightness) = if dark { tone.dark } else { tone.light };
    hsla(tone.hue, saturation, lightness, 1.0)
}

/// Dark or white ink, whichever reads better over `background`.
pub(super) fn ink_on(background: Hsla) -> Hsla {
    if contrast(background, LIGHT_INK) >= contrast(background, DARK_INK) {
        LIGHT_INK
    } else {
        DARK_INK
    }
}

/// How well text of one color reads on the other, from 1 (not at all) to 21,
/// by the WCAG definition.
pub(super) fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The share of light a color gives off, from 0 to 1.
fn luminance(color: Hsla) -> f32 {
    let linear = |channel: f32| {
        if channel <= 0.039_28 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    let rgb = color.to_rgb();
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_is_distinct_and_legible_in_both_themes() {
        for dark in [true, false] {
            let colors: Vec<_> = TabGroupColor::ALL
                .iter()
                .map(|name| color(*name, dark))
                .collect();
            for (at, one) in colors.iter().enumerate() {
                // Ink on the color reads, whichever ink is chosen.
                let ratio = contrast(*one, ink_on(*one));
                assert!(
                    ratio >= 4.5,
                    "{:?} is hard to read on (dark: {dark}, ratio {ratio})",
                    TabGroupColor::ALL[at]
                );
                for other in &colors[at + 1..] {
                    assert_ne!(one, other);
                }
            }
        }
    }

    #[test]
    fn dark_themes_get_lighter_colors_than_light_ones() {
        for name in TabGroupColor::ALL {
            assert!(
                color(name, true).l > color(name, false).l,
                "{name:?} should be brighter on dark"
            );
        }
    }

    #[test]
    fn ink_follows_the_background() {
        assert_eq!(ink_on(hsla(0.0, 0.0, 0.1, 1.0)), LIGHT_INK);
        assert_eq!(ink_on(hsla(0.0, 0.0, 0.9, 1.0)), DARK_INK);
        assert_eq!(ink_on(color(TabGroupColor::Yellow, true)), DARK_INK);
        assert_eq!(ink_on(color(TabGroupColor::Blue, false)), LIGHT_INK);
    }

    #[test]
    fn contrast_is_symmetric_and_spans_the_scale() {
        let (black, white) = (hsla(0.0, 0.0, 0.0, 1.0), hsla(0.0, 0.0, 1.0, 1.0));
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, black) - 21.0).abs() < 0.01);
        assert!((contrast(white, white) - 1.0).abs() < 1e-4);
    }
}
