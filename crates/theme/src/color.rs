use std::borrow::Cow;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// Color string that is not `#rrggbb` or `#rrggbbaa`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ParseColorError {
    /// The string does not start with `#`.
    #[error("invalid color {0:?}: expected a leading `#`")]
    MissingHash(String),
    /// The digit count is neither 6 nor 8.
    #[error("invalid color {0:?}: expected 6 or 8 hex digits (`#rrggbb` or `#rrggbbaa`)")]
    Length(String),
    /// A character is not a hex digit.
    #[error("invalid color {0:?}: `{1}` is not a hex digit")]
    Digit(String, char),
}

/// 8-bit RGBA color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    /// Red channel.
    pub r: u8,
    /// Green channel.
    pub g: u8,
    /// Blue channel.
    pub b: u8,
    /// Alpha channel, 255 is opaque.
    pub a: u8,
}

impl Color {
    /// Opaque color from RGB channels.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    /// Color from RGBA channels.
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// What this color looks like when painted over the opaque `backdrop`.
    ///
    /// Translucent theme colors such as hover tints only have a contrast
    /// once they are flattened onto what they cover.
    #[must_use]
    pub fn over(self, backdrop: Self) -> Self {
        let alpha = f32::from(self.a) / 255.0;
        backdrop.mix(Self::rgb(self.r, self.g, self.b), alpha)
    }

    /// This color moved `amount` of the way toward `other`: 0 is this color,
    /// 1 is `other`. The alpha channel is mixed along with the others.
    #[must_use]
    pub fn mix(self, other: Self, amount: f32) -> Self {
        let amount = amount.clamp(0.0, 1.0);
        let blend = |from: u8, to: u8| {
            let value = f32::from(to).mul_add(amount, f32::from(from) * (1.0 - amount));
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the value is a blend of two channels, within 0 to 255"
            )]
            let channel = value.round() as u8;
            channel
        };
        Self::rgba(
            blend(self.r, other.r),
            blend(self.g, other.g),
            blend(self.b, other.b),
            blend(self.a, other.a),
        )
    }

    /// Relative luminance as WCAG defines it: 0 for black, 1 for white.
    /// The alpha channel is ignored; flatten with [`over`](Self::over)
    /// first.
    #[must_use]
    pub fn luminance(self) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.0722f32.mul_add(
            linear(self.b),
            0.7152f32.mul_add(linear(self.g), 0.2126 * linear(self.r)),
        )
    }

    /// The WCAG contrast ratio between two opaque colors, from 1 (alike)
    /// to 21 (black on white). Text needs 4.5 to pass AA, and 3 when it is
    /// large or when it is a graphic that must stay visible.
    #[must_use]
    pub fn contrast(self, other: Self) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

impl FromStr for Color {
    type Err = ParseColorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let digits = s
            .strip_prefix('#')
            .ok_or_else(|| ParseColorError::MissingHash(s.to_owned()))?;
        if let Some(bad) = digits.chars().find(|c| !c.is_ascii_hexdigit()) {
            return Err(ParseColorError::Digit(s.to_owned(), bad));
        }
        if digits.len() != 6 && digits.len() != 8 {
            return Err(ParseColorError::Length(s.to_owned()));
        }
        let channel = |i: usize| {
            u8::from_str_radix(&digits[i * 2..i * 2 + 2], 16).expect("digits were validated as hex")
        };
        let a = if digits.len() == 8 { channel(3) } else { 255 };
        Ok(Self::rgba(channel(0), channel(1), channel(2), a))
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.r, self.g, self.b)?;
        if self.a != 255 {
            write!(f, "{:02x}", self.a)?;
        }
        Ok(())
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = Cow::<str>::deserialize(deserializer)?;
        text.parse().map_err(de::Error::custom)
    }
}

impl JsonSchema for Color {
    fn schema_name() -> Cow<'static, str> {
        "Color".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "pattern": "^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$",
            "description": "Color as #rrggbb or #rrggbbaa."
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rgb_and_rgba_case_insensitively() {
        assert_eq!("#1a2B3c".parse(), Ok(Color::rgb(0x1a, 0x2b, 0x3c)));
        assert_eq!("#1A2b3C80".parse(), Ok(Color::rgba(0x1a, 0x2b, 0x3c, 0x80)));
    }

    #[test]
    fn rejects_malformed_colors() {
        assert_eq!(
            "ffffff".parse::<Color>(),
            Err(ParseColorError::MissingHash("ffffff".into()))
        );
        assert_eq!(
            "#fff".parse::<Color>(),
            Err(ParseColorError::Length("#fff".into()))
        );
        assert_eq!(
            "#12345g".parse::<Color>(),
            Err(ParseColorError::Digit("#12345g".into(), 'g'))
        );
        assert!("".parse::<Color>().is_err());
        assert!("#ééé".parse::<Color>().is_err());
    }

    #[test]
    fn display_round_trips() {
        for text in ["#0a0b0c", "#0a0b0c80"] {
            let color: Color = text.parse().expect("valid color");
            assert_eq!(color.to_string(), text);
        }
    }

    #[test]
    fn contrast_spans_one_to_twenty_one() {
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        assert!((black.contrast(white) - 21.0).abs() < 0.01);
        assert!((white.contrast(black) - 21.0).abs() < 0.01);
        assert!((white.contrast(white) - 1.0).abs() < f32::EPSILON);
        // Mid grey on white is the textbook 4.0 case.
        let grey = Color::rgb(0x77, 0x77, 0x77);
        assert!((grey.contrast(white) - 4.48).abs() < 0.02);
    }

    #[test]
    fn mixing_moves_between_two_colors() {
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        assert_eq!(black.mix(white, 0.0), black);
        assert_eq!(black.mix(white, 1.0), white);
        assert_eq!(black.mix(white, 0.5), Color::rgb(128, 128, 128));
        // Out-of-range amounts stop at the ends.
        assert_eq!(black.mix(white, 2.0), white);
    }

    #[test]
    fn translucent_colors_flatten_onto_their_backdrop() {
        let white = Color::rgb(255, 255, 255);
        assert_eq!(Color::rgba(0, 0, 0, 0).over(white), white);
        assert_eq!(Color::rgba(0, 0, 0, 255).over(white), Color::rgb(0, 0, 0));
        assert_eq!(
            Color::rgba(0, 0, 0, 128).over(white),
            Color::rgb(127, 127, 127)
        );
    }

    #[test]
    fn error_message_names_the_input() {
        let err = "#12".parse::<Color>().expect_err("too short");
        assert_eq!(
            err.to_string(),
            "invalid color \"#12\": expected 6 or 8 hex digits (`#rrggbb` or `#rrggbbaa`)"
        );
    }
}
