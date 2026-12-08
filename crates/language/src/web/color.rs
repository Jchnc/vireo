//! Reading a color written in a stylesheet, to show it as a swatch beside the word that names it.
//!
//! The ways of writing a color that need nothing but the text are read: `#rgb`, `#rgba`,
//! `#rrggbb`, `#rrggbbaa`, the names of the colors, `transparent`, and the functions `rgb()`,
//! `rgba()`, `hsl()` and `hsla()` in both their old (commas) and new (spaces and a slash)
//! forms. Anything that depends on something else, such as `var(--x)`, `currentcolor` or
//! `color-mix()`, is not a color to draw.

use std::collections::HashMap;
use std::sync::OnceLock;

/// The named colors and their red, green and blue as hexadecimal.
const NAMED: &str = "\
aliceblue f0f8ff antiquewhite faebd7 aqua 00ffff aquamarine 7fffd4 azure f0ffff beige f5f5dc \
bisque ffe4c4 black 000000 blanchedalmond ffebcd blue 0000ff blueviolet 8a2be2 brown a52a2a \
burlywood deb887 cadetblue 5f9ea0 chartreuse 7fff00 chocolate d2691e coral ff7f50 \
cornflowerblue 6495ed cornsilk fff8dc crimson dc143c cyan 00ffff darkblue 00008b darkcyan 008b8b \
darkgoldenrod b8860b darkgray a9a9a9 darkgreen 006400 darkgrey a9a9a9 darkkhaki bdb76b \
darkmagenta 8b008b darkolivegreen 556b2f darkorange ff8c00 darkorchid 9932cc darkred 8b0000 \
darksalmon e9967a darkseagreen 8fbc8f darkslateblue 483d8b darkslategray 2f4f4f \
darkslategrey 2f4f4f darkturquoise 00ced1 darkviolet 9400d3 deeppink ff1493 deepskyblue 00bfff \
dimgray 696969 dimgrey 696969 dodgerblue 1e90ff firebrick b22222 floralwhite fffaf0 \
forestgreen 228b22 fuchsia ff00ff gainsboro dcdcdc ghostwhite f8f8ff gold ffd700 \
goldenrod daa520 gray 808080 green 008000 greenyellow adff2f grey 808080 honeydew f0fff0 \
hotpink ff69b4 indianred cd5c5c indigo 4b0082 ivory fffff0 khaki f0e68c lavender e6e6fa \
lavenderblush fff0f5 lawngreen 7cfc00 lemonchiffon fffacd lightblue add8e6 lightcoral f08080 \
lightcyan e0ffff lightgoldenrodyellow fafad2 lightgray d3d3d3 lightgreen 90ee90 \
lightgrey d3d3d3 lightpink ffb6c1 lightsalmon ffa07a lightseagreen 20b2aa lightskyblue 87cefa \
lightslategray 778899 lightslategrey 778899 lightsteelblue b0c4de lightyellow ffffe0 \
lime 00ff00 limegreen 32cd32 linen faf0e6 magenta ff00ff maroon 800000 \
mediumaquamarine 66cdaa mediumblue 0000cd mediumorchid ba55d3 mediumpurple 9370db \
mediumseagreen 3cb371 mediumslateblue 7b68ee mediumspringgreen 00fa9a mediumturquoise 48d1cc \
mediumvioletred c71585 midnightblue 191970 mintcream f5fffa mistyrose ffe4e1 moccasin ffe4b5 \
navajowhite ffdead navy 000080 oldlace fdf5e6 olive 808000 olivedrab 6b8e23 orange ffa500 \
orangered ff4500 orchid da70d6 palegoldenrod eee8aa palegreen 98fb98 paleturquoise afeeee \
palevioletred db7093 papayawhip ffefd5 peachpuff ffdab9 peru cd853f pink ffc0cb plum dda0dd \
powderblue b0e0e6 purple 800080 rebeccapurple 663399 red ff0000 rosybrown bc8f8f \
royalblue 4169e1 saddlebrown 8b4513 salmon fa8072 sandybrown f4a460 seagreen 2e8b57 \
seashell fff5ee sienna a0522d silver c0c0c0 skyblue 87ceeb slateblue 6a5acd slategray 708090 \
slategrey 708090 snow fffafa springgreen 00ff7f steelblue 4682b4 tan d2b48c teal 008080 \
thistle d8bfd8 tomato ff6347 turquoise 40e0d0 violet ee82ee wheat f5deb3 white ffffff \
whitesmoke f5f5f5 yellow ffff00 yellowgreen 9acd32";

fn named() -> &'static HashMap<&'static str, [u8; 3]> {
    static NAMED_COLORS: OnceLock<HashMap<&'static str, [u8; 3]>> = OnceLock::new();
    NAMED_COLORS.get_or_init(|| {
        let mut words = NAMED.split_whitespace();
        let mut colors = HashMap::new();
        while let (Some(name), Some(hex)) = (words.next(), words.next()) {
            if let Some([red, green, blue, _]) = hex_color(hex) {
                colors.insert(name, [red, green, blue]);
            }
        }
        colors
    })
}

/// The red, green, blue and alpha of the color `text` writes, each from 0 to 255, when it is one
/// that can be drawn without anything else.
#[must_use]
pub fn color_of(text: &str) -> Option<[u8; 4]> {
    let text = text.trim().trim_end_matches(';').trim();
    if let Some(hex) = text.strip_prefix('#') {
        return hex_color(hex);
    }
    let lower = text.to_ascii_lowercase();
    if lower == "transparent" {
        return Some([0, 0, 0, 0]);
    }
    if let Some((name, arguments)) = lower.split_once('(') {
        let arguments = arguments.strip_suffix(')')?;
        return match name.trim() {
            "rgb" | "rgba" => rgb_function(arguments),
            "hsl" | "hsla" => hsl_function(arguments),
            _ => None,
        };
    }
    named()
        .get(lower.as_str())
        .map(|[red, green, blue]| [*red, *green, *blue, 255])
}

/// `rgb` as hexadecimal digits without the `#`.
fn hex_color(hex: &str) -> Option<[u8; 4]> {
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |at: usize| u8::from_str_radix(&hex[at..=at], 16).ok().map(|d| d * 17);
    let pair = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    match hex.len() {
        3 => Some([digit(0)?, digit(1)?, digit(2)?, 255]),
        4 => Some([digit(0)?, digit(1)?, digit(2)?, digit(3)?]),
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 255]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

/// The parts of the arguments of a color function, which commas, spaces and a slash separate.
fn parts(arguments: &str) -> Vec<&str> {
    arguments
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect()
}

/// A number or a percentage as a fraction of `full` (so `50%` is half of it).
fn amount(part: &str, full: f64) -> Option<f64> {
    match part.strip_suffix('%') {
        Some(percent) => percent
            .parse::<f64>()
            .ok()
            .map(|value| value / 100.0 * full),
        None => part.parse::<f64>().ok(),
    }
}

/// The alpha of the last part of a function, from 0 to 255; opaque when there is none.
fn alpha(part: Option<&&str>) -> Option<u8> {
    match part {
        None => Some(255),
        Some(part) => Some(to_byte(amount(part, 1.0)? * 255.0)),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is clamped to the range of a byte first"
)]
fn to_byte(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn rgb_function(arguments: &str) -> Option<[u8; 4]> {
    let parts = parts(arguments);
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let channel = |part: &str| Some(to_byte(amount(part, 255.0)?));
    Some([
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        alpha(parts.get(3))?,
    ])
}

fn hsl_function(arguments: &str) -> Option<[u8; 4]> {
    let parts = parts(arguments);
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let hue = angle(parts[0])?;
    let saturation = amount(parts[1], 1.0)?.clamp(0.0, 1.0);
    let lightness = amount(parts[2], 1.0)?.clamp(0.0, 1.0);
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (red, green, blue) = match sector {
        s if s < 1.0 => (chroma, second, 0.0),
        s if s < 2.0 => (second, chroma, 0.0),
        s if s < 3.0 => (0.0, chroma, second),
        s if s < 4.0 => (0.0, second, chroma),
        s if s < 5.0 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let base = lightness - chroma / 2.0;
    let byte = |channel: f64| to_byte((channel + base) * 255.0);
    Some([byte(red), byte(green), byte(blue), alpha(parts.get(3))?])
}

/// A hue in degrees, from 0 up to 360.
fn angle(part: &str) -> Option<f64> {
    let (number, turns) = if let Some(number) = part.strip_suffix("deg") {
        (number, 1.0)
    } else if let Some(number) = part.strip_suffix("grad") {
        (number, 360.0 / 400.0)
    } else if let Some(number) = part.strip_suffix("rad") {
        (number, 180.0 / std::f64::consts::PI)
    } else if let Some(number) = part.strip_suffix("turn") {
        (number, 360.0)
    } else {
        (part, 1.0)
    };
    let degrees = number.parse::<f64>().ok()? * turns;
    Some(degrees.rem_euclid(360.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::css_data::COLORS;

    #[test]
    fn hexadecimal_colors_come_in_four_lengths() {
        assert_eq!(color_of("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(color_of("#1a2"), Some([0x11, 0xaa, 0x22, 255]));
        assert_eq!(color_of("#f008"), Some([255, 0, 0, 0x88]));
        assert_eq!(color_of("#3b82f6"), Some([0x3b, 0x82, 0xf6, 255]));
        assert_eq!(color_of("#3B82F680;"), Some([0x3b, 0x82, 0xf6, 0x80]));
        for bad in ["#", "#ff", "#fffff", "#ggg", "#1234567", "fff"] {
            assert_eq!(color_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_name_the_completion_offers_is_a_color_but_currentcolor() {
        for name in COLORS.split_whitespace() {
            assert_eq!(color_of(name).is_some(), name != "currentcolor", "{name}");
        }
        assert_eq!(color_of("Rebeccapurple"), Some([0x66, 0x33, 0x99, 255]));
        assert_eq!(color_of("transparent"), Some([0, 0, 0, 0]));
        assert_eq!(color_of("tomato"), Some([255, 99, 71, 255]));
        assert_eq!(color_of("grey"), color_of("gray"));
    }

    #[test]
    fn the_functions_are_read_in_both_forms() {
        assert_eq!(color_of("rgb(255, 128, 0)"), Some([255, 128, 0, 255]));
        assert_eq!(color_of("rgb(255 128 0 / 50%)"), Some([255, 128, 0, 128]));
        assert_eq!(color_of("rgba(0,0,0,.5)"), Some([0, 0, 0, 128]));
        assert_eq!(color_of("rgb(100%, 0%, 50%)"), Some([255, 0, 128, 255]));
        assert_eq!(color_of("hsl(0, 100%, 50%)"), Some([255, 0, 0, 255]));
        assert_eq!(color_of("hsl(120deg 100% 25%)"), Some([0, 128, 0, 255]));
        assert_eq!(
            color_of("hsla(240, 100%, 50%, 0.5)"),
            Some([0, 0, 255, 128])
        );
        assert_eq!(color_of("hsl(0.5turn 100% 50%)"), Some([0, 255, 255, 255]));
        assert_eq!(color_of("hsl(-120 100% 50%)"), Some([0, 0, 255, 255]));
    }

    #[test]
    fn what_depends_on_something_else_is_not_drawn() {
        for text in [
            "currentcolor",
            "inherit",
            "var(--accent)",
            "color-mix(in srgb, red, blue)",
            "rgb(var(--r) 0 0)",
            "rgb(1, 2)",
            "$primary",
            "red blue",
            "",
        ] {
            assert_eq!(color_of(text), None, "{text}");
        }
    }
}
