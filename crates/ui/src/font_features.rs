//! OpenType features of a font, as the settings write them.
//!
//! A font that has ligatures draws `=>` or `!==` as one shape. Whether it does is a feature of the
//! font, which the text system turns on or off for the text it shapes; the settings name the
//! features either as a plain switch or as a list in the notation of CSS's
//! `font-feature-settings`: `'calt', 'liga' off, 'ss01', 'cv02' 3`.

use std::sync::Arc;

use gpui_kit::FontFeatures;

/// Features that make up the ligatures of a font. The text system turns each of them on unless
/// told otherwise, so these are the ones a switch has to turn off.
const LIGATURE_TAGS: [&str; 3] = ["calt", "liga", "clig"];

/// The features of text drawn with ligatures when `enabled`, or without them.
///
/// Fonts that have no ligatures draw the same either way.
#[must_use]
pub fn ligatures(enabled: bool) -> FontFeatures {
    if enabled {
        return FontFeatures::default();
    }
    FontFeatures(Arc::new(
        LIGATURE_TAGS
            .iter()
            .map(|tag| ((*tag).to_owned(), 0))
            .collect(),
    ))
}

/// The features a list such as `'calt', 'ss01', 'liga' off, 'cv02' 3` names: each is a tag of four
/// characters, in single or double quotes or bare, and may be followed by `on`, `off` or a
/// number, which is `on` when left out. Text that names none asks for the font's own defaults.
///
/// A feature named twice keeps the last value. The error says which feature is wrong.
pub fn parse_features(text: &str) -> Result<FontFeatures, String> {
    let mut features: Vec<(String, u32)> = Vec::new();
    for item in text
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
    {
        let (tag, value) = parse_item(item)?;
        match features.iter_mut().find(|(known, _)| *known == tag) {
            Some(entry) => entry.1 = value,
            None => features.push((tag, value)),
        }
    }
    Ok(FontFeatures(Arc::new(features)))
}

/// One `tag` or `tag value` of a list.
fn parse_item(item: &str) -> Result<(String, u32), String> {
    let (tag, rest) = match item.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let inner = &item[1..];
            let end = inner
                .find(quote)
                .ok_or_else(|| format!("{item} is missing its closing quote."))?;
            (&inner[..end], &inner[end + 1..])
        }
        _ => item.split_once(char::is_whitespace).unwrap_or((item, "")),
    };
    if tag.len() != 4 || !tag.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return Err(format!(
            "'{tag}' is not a feature: a tag has four characters, such as 'calt' or 'ss01'."
        ));
    }
    let value = match rest.trim() {
        "" | "on" => 1,
        "off" => 0,
        number => number.parse().map_err(|_| {
            format!("'{number}' is not a value of '{tag}': use on, off or a number.")
        })?,
    };
    Ok((tag.to_owned(), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: [(&str, u32); 0] = [];

    fn list(features: &FontFeatures) -> Vec<(&str, u32)> {
        features
            .tag_value_list()
            .iter()
            .map(|(tag, value)| (tag.as_str(), *value))
            .collect()
    }

    #[test]
    fn ligatures_are_the_fonts_own_until_switched_off() {
        assert_eq!(list(&ligatures(true)), NONE);
        assert_eq!(
            list(&ligatures(false)),
            [("calt", 0), ("liga", 0), ("clig", 0)]
        );
    }

    #[test]
    fn a_list_names_features_with_or_without_quotes_and_values() {
        let features = parse_features("'calt', \"liga\" off, ss01 on, 'cv02' 3,zero").expect("ok");
        assert_eq!(
            list(&features),
            [
                ("calt", 1),
                ("liga", 0),
                ("ss01", 1),
                ("cv02", 3),
                ("zero", 1)
            ]
        );
    }

    #[test]
    fn a_feature_named_twice_keeps_the_last_value() {
        let features = parse_features("'liga', 'ss01', 'liga' 0,").expect("ok");
        assert_eq!(list(&features), [("liga", 0), ("ss01", 1)]);
    }

    #[test]
    fn text_without_features_asks_for_the_defaults() {
        assert_eq!(list(&parse_features("").expect("ok")), NONE);
        assert_eq!(list(&parse_features(" , ").expect("ok")), NONE);
    }

    #[test]
    fn what_is_not_a_feature_is_said() {
        for (text, mentions) in [
            ("'ss1'", "'ss1'"),
            ("'liga' maybe", "maybe"),
            ("'liga", "closing quote"),
            ("calt, ligature", "'ligature'"),
            ("'liga' -1", "-1"),
        ] {
            let error = parse_features(text).expect_err(text);
            assert!(error.contains(mentions), "{text}: {error}");
        }
    }
}
