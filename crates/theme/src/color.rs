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
    fn error_message_names_the_input() {
        let err = "#12".parse::<Color>().expect_err("too short");
        assert_eq!(
            err.to_string(),
            "invalid color \"#12\": expected 6 or 8 hex digits (`#rrggbb` or `#rrggbbaa`)"
        );
    }
}
