//! Colors: hex, RGB, HSL and OKLCH into one another, and a random one.

use std::fmt::Write as _;

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Color;

/// A color: red, green, blue and opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rgba {
    rgb: [u8; 3],
    alpha: f64,
}

/// How a color was written, so the answers leave that one out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Hex,
    Rgb,
    Hsl,
    Oklch,
    /// Not written: made at random.
    Random,
}

/// The hue (degrees), saturation and lightness (percent) of `rgb`.
fn to_hsl(rgb: [u8; 3]) -> (u16, u8, u8) {
    let [red, green, blue] = rgb.map(|part| f64::from(part) / 255.0);
    let top = rgb.iter().copied().max().unwrap_or(0);
    let bottom = rgb.iter().copied().min().unwrap_or(0);
    let (max, min) = (f64::from(top) / 255.0, f64::from(bottom) / 255.0);
    let lightness = f64::midpoint(max, min);
    let delta = max - min;
    if top == bottom {
        return (0, 0, (lightness * 100.0).round() as u8);
    }
    let saturation = delta / (1.0 - (2.0 * lightness - 1.0).abs());
    let hue = if rgb[0] == top {
        ((green - blue) / delta).rem_euclid(6.0)
    } else if rgb[1] == top {
        (blue - red) / delta + 2.0
    } else {
        (red - green) / delta + 4.0
    } * 60.0;
    (
        (hue.round() as u16) % 360,
        (saturation * 100.0).round() as u8,
        (lightness * 100.0).round() as u8,
    )
}

/// The color of a hue (degrees), saturation and lightness (percent).
fn from_hsl(hue: f64, saturation: f64, lightness: f64) -> [u8; 3] {
    let (saturation, lightness) = (saturation / 100.0, lightness / 100.0);
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue.rem_euclid(360.0) / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let channels = match sector as u8 {
        0 => [chroma, second, 0.0],
        1 => [second, chroma, 0.0],
        2 => [0.0, chroma, second],
        3 => [0.0, second, chroma],
        4 => [second, 0.0, chroma],
        _ => [chroma, 0.0, second],
    };
    let floor = lightness - chroma / 2.0;
    channels.map(|part| ((part + floor) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// The linear light of a channel of sRGB, 0 to 1.
fn linear(channel: u8) -> f64 {
    let value = f64::from(channel) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// The channel of sRGB for a linear light, clamped to what a screen shows.
fn gamma(light: f64) -> u8 {
    let light = light.clamp(0.0, 1.0);
    let value = if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    };
    (value * 255.0).round() as u8
}

/// The lightness (0 to 1), chroma and hue (degrees) of `rgb` in OKLCH, which
/// is even to the eye in a way HSL is not.
fn to_oklch(rgb: [u8; 3]) -> (f64, f64, f64) {
    let [red, green, blue] = rgb.map(linear);
    // The cone responses, compressed by a cube root.
    let long = (0.412_221_470_8 * red + 0.536_332_536_3 * green + 0.051_445_992_9 * blue).cbrt();
    let medium = (0.211_903_498_2 * red + 0.680_699_545_1 * green + 0.107_396_956_6 * blue).cbrt();
    let short = (0.088_302_461_9 * red + 0.281_718_837_6 * green + 0.629_978_700_5 * blue).cbrt();
    let lightness = 0.210_454_255_3 * long + 0.793_617_785 * medium - 0.004_072_046_8 * short;
    let along = 1.977_998_495_1 * long - 2.428_592_205 * medium + 0.450_593_709_9 * short;
    let across = 0.025_904_037_1 * long + 0.782_771_766_2 * medium - 0.808_675_766 * short;
    let chroma = along.hypot(across);
    // A gray has no hue worth telling.
    let hue = if chroma < 1e-4 {
        0.0
    } else {
        across.atan2(along).to_degrees().rem_euclid(360.0)
    };
    (lightness, chroma, hue)
}

/// The color of a lightness (0 to 1), chroma and hue (degrees) of OKLCH,
/// brought into the range of a screen.
fn from_oklch(lightness: f64, chroma: f64, hue: f64) -> [u8; 3] {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (along, across) = (chroma * cos, chroma * sin);
    let long = (lightness + 0.396_337_777_4 * along + 0.215_803_757_3 * across).powi(3);
    let medium = (lightness - 0.105_561_345_8 * along - 0.063_854_172_8 * across).powi(3);
    let short = (lightness - 0.089_484_177_5 * along - 1.291_485_548 * across).powi(3);
    [
        gamma(4.076_741_662_1 * long - 3.307_711_591_3 * medium + 0.230_969_929_2 * short),
        gamma(-1.268_438_004_6 * long + 2.609_757_401_1 * medium - 0.341_319_396_5 * short),
        gamma(-0.004_196_086_3 * long - 0.703_418_614_7 * medium + 1.707_614_701 * short),
    ]
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.strip_prefix('#')?;
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = |at: usize, long: bool| -> Option<u8> {
        if long {
            u8::from_str_radix(digits.get(at * 2..at * 2 + 2)?, 16).ok()
        } else {
            let digit = u8::from_str_radix(digits.get(at..=at)?, 16).ok()?;
            Some(digit * 17)
        }
    };
    let long = match digits.len() {
        3 | 4 => false,
        6 | 8 => true,
        _ => return None,
    };
    let has_alpha = matches!(digits.len(), 4 | 8);
    Some(Rgba {
        rgb: [value(0, long)?, value(1, long)?, value(2, long)?],
        alpha: if has_alpha {
            f64::from(value(3, long)?) / 255.0
        } else {
            1.0
        },
    })
}

/// The numbers inside `name(...)`, separated by commas, blanks or a slash.
fn arguments<'a>(text: &'a str, names: &[&str]) -> Option<Vec<&'a str>> {
    let text = text.trim();
    let open = text.find('(')?;
    let name = text[..open].trim();
    if !names
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
    {
        return None;
    }
    let inside = text[open + 1..].strip_suffix(')')?;
    let parts: Vec<&str> = inside
        .split([',', '/', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    (3..=4).contains(&parts.len()).then_some(parts)
}

/// A number, or a percent that is `scale` at 100%.
fn number(text: &str, scale: f64) -> Option<f64> {
    match text.strip_suffix('%') {
        Some(percent) => percent.parse::<f64>().ok().map(|n| n / 100.0 * scale),
        None => text.parse().ok(),
    }
}

fn parse_rgb(text: &str) -> Option<Rgba> {
    let parts = arguments(text, &["rgb", "rgba"])?;
    let channel = |at: usize| {
        number(parts[at], 255.0)
            .filter(|value| (0.0..=255.0).contains(&value.round()))
            .map(|value| value.round() as u8)
    };
    Some(Rgba {
        rgb: [channel(0)?, channel(1)?, channel(2)?],
        alpha: opacity(parts.get(3).copied())?,
    })
}

fn parse_hsl(text: &str) -> Option<(Rgba, [u8; 3])> {
    let parts = arguments(text, &["hsl", "hsla"])?;
    let hue = parts[0].trim_end_matches("deg").parse::<f64>().ok()?;
    let saturation = number(parts[1], 100.0).filter(|s| (0.0..=100.0).contains(s))?;
    let lightness = number(parts[2], 100.0).filter(|l| (0.0..=100.0).contains(l))?;
    let rgb = from_hsl(hue, saturation, lightness);
    Some((
        Rgba {
            rgb,
            alpha: opacity(parts.get(3).copied())?,
        },
        rgb,
    ))
}

/// `oklch(70% 0.19 50)`: lightness as a percent or from 0 to 1, chroma, hue.
fn parse_oklch(text: &str) -> Option<Rgba> {
    let parts = arguments(text, &["oklch"])?;
    let lightness = number(parts[0], 1.0).filter(|l| (0.0..=1.0).contains(l))?;
    let chroma = number(parts[1], 0.4).filter(|c| (0.0..=0.5).contains(c))?;
    let hue = parts[2].trim_end_matches("deg").parse::<f64>().ok()?;
    Some(Rgba {
        rgb: from_oklch(lightness, chroma, hue),
        alpha: opacity(parts.get(3).copied())?,
    })
}

/// An opacity such as `0.5` or `50%`; opaque when not given.
fn opacity(text: Option<&str>) -> Option<f64> {
    match text {
        None => Some(1.0),
        Some(text) => number(text, 1.0).filter(|alpha| (0.0..=1.0).contains(alpha)),
    }
}

/// The color written in `text`, and how.
fn parse(text: &str) -> Option<(Rgba, Form)> {
    let text = text.trim();
    if let Some(color) = parse_hex(text) {
        return Some((color, Form::Hex));
    }
    if let Some(color) = parse_rgb(text) {
        return Some((color, Form::Rgb));
    }
    if let Some((color, _)) = parse_hsl(text) {
        return Some((color, Form::Hsl));
    }
    parse_oklch(text).map(|color| (color, Form::Oklch))
}

fn hex(color: Rgba) -> String {
    let [r, g, b] = color.rgb;
    let mut text = format!("#{r:02x}{g:02x}{b:02x}");
    if color.alpha < 1.0 {
        let _ = write!(text, "{:02x}", (color.alpha * 255.0).round() as u8);
    }
    text
}

fn alpha_suffix(color: Rgba) -> String {
    if color.alpha < 1.0 {
        let alpha = format!("{:.2}", color.alpha);
        format!(", {}", alpha.trim_end_matches('0').trim_end_matches('.'))
    } else {
        String::new()
    }
}

fn rgb_text(color: Rgba) -> String {
    let [r, g, b] = color.rgb;
    let name = if color.alpha < 1.0 { "rgba" } else { "rgb" };
    format!("{name}({r}, {g}, {b}{})", alpha_suffix(color))
}

fn hsl_text(color: Rgba) -> String {
    let (h, s, l) = to_hsl(color.rgb);
    let name = if color.alpha < 1.0 { "hsla" } else { "hsl" };
    format!("{name}({h}, {s}%, {l}%{})", alpha_suffix(color))
}

fn oklch_text(color: Rgba) -> String {
    let (l, c, h) = to_oklch(color.rgb);
    let name = "oklch";
    let alpha = if color.alpha < 1.0 {
        format!(" / {}", alpha_suffix(color).trim_start_matches(", "))
    } else {
        String::new()
    };
    format!("{name}({:.1}% {c:.3} {h:.1}{alpha})", l * 100.0)
}

/// The answers for `color`, one for each way of writing it but `form`.
fn answers(color: Rgba, form: Form) -> Vec<Answer> {
    let mut answers = Vec::new();
    for (written, label, text) in [
        (Form::Hex, "Hex", hex(color)),
        (Form::Rgb, "RGB", rgb_text(color)),
        (Form::Hsl, "HSL", hsl_text(color)),
        (Form::Oklch, "OKLCH", oklch_text(color)),
    ] {
        if written != form {
            answers.push(Answer::new(Glyph::Palette, label, text).swatch(color.rgb));
        }
    }
    answers
}

impl PaletteTool for Color {
    fn name(&self) -> &'static str {
        "Color"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Convert between hex, RGB, HSL and OKLCH"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Palette
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("", "#hex | rgb() | hsl() | oklch()", "#ff8800"),
            Usage::new("color", "[random]", "color random"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let text = request.text.trim();
        let asked = after_keyword(text, &["color", "colour"]);
        if let Some((color, form)) = parse(asked.unwrap_or(text)) {
            return answers(color, form);
        }
        let random = matches!(asked, Some("" | "random"))
            || text.eq_ignore_ascii_case("random color")
            || text.eq_ignore_ascii_case("random colour");
        if !random {
            return Vec::new();
        }
        let mut bytes = [0; 3];
        rng.fill(&mut bytes);
        let color = Rgba {
            rgb: bytes,
            alpha: 1.0,
        };
        answers(color, Form::Random)
            .into_iter()
            .map(Answer::fresh)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ask;

    #[test]
    fn hex_converts_to_rgb_hsl_and_oklch() {
        let answers = ask("#ff8800");
        assert_eq!(answers.len(), 3);
        assert_eq!(answers[0].text, "rgb(255, 136, 0)");
        assert_eq!(answers[1].text, "hsl(32, 100%, 50%)");
        assert_eq!(answers[2].text, "oklch(74.4% 0.181 56.5)");
        assert_eq!(answers[0].swatch, Some([255, 136, 0]));
    }

    #[test]
    fn oklch_is_read_and_goes_round() {
        assert_eq!(ask("oklch(74.4% 0.181 56.5)")[0].text, "#ff8800");
        assert_eq!(ask("oklch(0.5 0 0)")[0].text, "#636363");
        assert_eq!(ask("oklch(100% 0 0)")[0].text, "#ffffff");
        assert_eq!(ask("oklch(0 0 0)")[0].text, "#000000");
        assert!(ask("oklch(2 0 0)").is_empty());
        for rgb in [[12, 200, 90], [250, 3, 40], [128, 128, 128], [0, 0, 255]] {
            let (l, c, h) = to_oklch(rgb);
            assert_eq!(from_oklch(l, c, h), rgb);
        }
    }

    #[test]
    fn every_way_of_writing_a_color_is_read() {
        assert_eq!(ask("#f80")[0].text, "rgb(255, 136, 0)");
        assert_eq!(ask("rgb(255 136 0)")[0].text, "#ff8800");
        assert_eq!(ask("rgb(100%, 0%, 0%)")[0].text, "#ff0000");
        assert_eq!(ask("hsl(120, 100%, 25%)")[0].text, "#008000");
        assert_eq!(ask("hsl(120deg 100% 25%)")[0].text, "#008000");
        assert_eq!(ask("color #00F")[0].text, "rgb(0, 0, 255)");
    }

    #[test]
    fn opacity_is_kept() {
        assert_eq!(ask("#ff880080")[0].text, "rgba(255, 136, 0, 0.5)");
        assert_eq!(ask("rgba(255, 136, 0, 0.5)")[0].text, "#ff880080");
        assert_eq!(ask("rgb(0 0 0 / 50%)")[0].text, "#00000080");
    }

    #[test]
    fn hsl_and_rgb_agree_on_the_primaries_and_grays() {
        for (rgb, hsl) in [
            ([255, 0, 0], (0, 100, 50)),
            ([0, 255, 0], (120, 100, 50)),
            ([0, 0, 255], (240, 100, 50)),
            ([255, 255, 255], (0, 0, 100)),
            ([0, 0, 0], (0, 0, 0)),
            ([128, 128, 128], (0, 0, 50)),
        ] {
            assert_eq!(to_hsl(rgb), hsl);
            let (h, s, l) = hsl;
            assert_eq!(from_hsl(f64::from(h), f64::from(s), f64::from(l)), rgb);
        }
    }

    #[test]
    fn a_color_goes_round_within_a_unit_of_rounding() {
        for rgb in [[12, 200, 99], [250, 3, 77], [64, 64, 200]] {
            let (h, s, l) = to_hsl(rgb);
            let back = from_hsl(f64::from(h), f64::from(s), f64::from(l));
            for (a, b) in rgb.iter().zip(back) {
                assert!(a.abs_diff(b) <= 3, "{rgb:?} {back:?}");
            }
        }
    }

    #[test]
    fn what_is_not_a_color_is_left_alone() {
        for text in [
            "#ff",
            "#ggg",
            "#12345",
            "rgb(256, 0, 0)",
            "rgb(1, 2)",
            "hsl(0, 101%, 0%)",
            "ff8800",
            "color banana",
        ] {
            assert!(ask(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_random_color_comes_in_every_form() {
        for text in ["random color", "color", "color random"] {
            let answers = ask(text);
            assert_eq!(answers.len(), 4, "{text}");
            assert!(answers.iter().all(|answer| answer.fresh));
            assert!(answers[0].text.starts_with('#'));
        }
    }
}
