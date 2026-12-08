//! The ligatures of a font, as a setting.
//!
//! A font such as Fira Code or Cascadia Code draws `=>` or `!==` as one shape. The settings turn
//! that on or off with `true` or `false`, or name the OpenType features of the font to turn on
//! (and off), such as `"'calt', 'ss01', 'liga' off"`, as CSS's `font-feature-settings` does.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use vireo_ui::gpui::FontFeatures;

/// Whether text is drawn with the ligatures of its font, or with which features.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontLigatures {
    /// The ligatures of the font are on or off.
    Enabled(bool),
    /// The features that are named, in the notation of CSS: a list of `'tag'`, with `on`, `off` or
    /// a number after it when it is not simply on.
    Features(String),
}

impl FontLigatures {
    /// The features the text system shapes text with.
    pub fn features(&self) -> FontFeatures {
        match self {
            Self::Enabled(enabled) => vireo_ui::ligatures(*enabled),
            Self::Features(list) => vireo_ui::parse_features(list).unwrap_or_default(),
        }
    }

    /// What is written in the settings editor's field: `on`, `off` or the features.
    pub fn field_text(&self) -> String {
        match self {
            Self::Enabled(true) => "on".to_owned(),
            Self::Enabled(false) => "off".to_owned(),
            Self::Features(list) => list.clone(),
        }
    }

    /// What a field of the settings editor holds: `on` (or nothing), `off`, or a list of
    /// features. The error says what is wrong with the list.
    pub fn from_field(text: &str) -> Result<Self, String> {
        match text.trim() {
            "" | "on" | "true" => Ok(Self::Enabled(true)),
            "off" | "false" => Ok(Self::Enabled(false)),
            list => vireo_ui::parse_features(list).map(|_| Self::Features(list.to_owned())),
        }
    }
}

impl Serialize for FontLigatures {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Enabled(enabled) => serializer.serialize_bool(*enabled),
            Self::Features(list) => serializer.serialize_str(list),
        }
    }
}

impl<'de> Deserialize<'de> for FontLigatures {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Reader;

        impl Visitor<'_> for Reader {
            type Value = FontLigatures;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter
                    .write_str("true, false or a list of font features such as \"'calt', 'ss01'\"")
            }

            fn visit_bool<E: de::Error>(self, value: bool) -> Result<FontLigatures, E> {
                Ok(FontLigatures::Enabled(value))
            }

            fn visit_str<E: de::Error>(self, value: &str) -> Result<FontLigatures, E> {
                vireo_ui::parse_features(value).map_err(E::custom)?;
                Ok(if value.trim().is_empty() {
                    FontLigatures::Enabled(true)
                } else {
                    FontLigatures::Features(value.trim().to_owned())
                })
            }
        }

        deserializer.deserialize_any(Reader)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(value: &serde_json::Value) -> Result<FontLigatures, String> {
        serde_json::from_value(value.clone()).map_err(|error| error.to_string())
    }

    fn list(ligatures: &FontLigatures) -> Vec<(String, u32)> {
        ligatures.features().tag_value_list().to_vec()
    }

    #[test]
    fn a_switch_or_a_list_of_features_is_read_and_written_back() {
        for value in [json!(true), json!(false), json!("'calt', 'ss01' 2")] {
            let ligatures = read(&value).expect("accepted");
            assert_eq!(serde_json::to_value(&ligatures).expect("written"), value);
        }
    }

    #[test]
    fn a_switch_turns_the_ligatures_of_the_font_on_or_off() {
        assert_eq!(
            list(&FontLigatures::Enabled(true)),
            Vec::<(String, u32)>::new()
        );
        let off = list(&FontLigatures::Enabled(false));
        for tag in ["calt", "liga", "clig"] {
            assert!(off.contains(&(tag.to_owned(), 0)), "{tag}");
        }
    }

    #[test]
    fn named_features_are_passed_on_as_written() {
        let ligatures = read(&json!("'calt' off, 'ss01', \"zero\" 1")).expect("accepted");
        assert_eq!(
            list(&ligatures),
            [
                ("calt".to_owned(), 0),
                ("ss01".to_owned(), 1),
                ("zero".to_owned(), 1)
            ]
        );
    }

    #[test]
    fn what_is_not_a_switch_or_a_list_of_features_is_refused_with_a_reason() {
        let wrong = read(&json!("ss1")).expect_err("not a tag");
        assert!(wrong.contains("'ss1'"), "{wrong}");
        let number = read(&json!(3)).expect_err("not a switch");
        assert!(number.contains("true, false or a list"), "{number}");
    }

    #[test]
    fn an_empty_list_leaves_the_ligatures_on() {
        assert_eq!(read(&json!("  ")), Ok(FontLigatures::Enabled(true)));
    }

    #[test]
    fn the_field_of_the_settings_editor_says_on_off_or_the_features() {
        for (text, expected) in [
            ("", FontLigatures::Enabled(true)),
            (" on ", FontLigatures::Enabled(true)),
            ("false", FontLigatures::Enabled(false)),
            ("off", FontLigatures::Enabled(false)),
            (
                "'ss01', 'zero'",
                FontLigatures::Features("'ss01', 'zero'".into()),
            ),
        ] {
            assert_eq!(FontLigatures::from_field(text), Ok(expected), "{text}");
        }
        assert!(FontLigatures::from_field("'ss1'").is_err());
        for ligatures in [
            FontLigatures::Enabled(true),
            FontLigatures::Enabled(false),
            FontLigatures::Features("'ss01'".into()),
        ] {
            assert_eq!(
                FontLigatures::from_field(&ligatures.field_text()),
                Ok(ligatures)
            );
        }
    }
}
