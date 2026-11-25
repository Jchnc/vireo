//! The comment tags of the settings: what a comment starts with to be
//! tinted, and how.

use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use vireo_editor_view::{AccentColor, AccentTag};

/// A color of a tag, written as the name of one of the theme's or as
/// `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagColor(pub AccentColor);

impl Serialize for TagColor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for TagColor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse().map(Self).map_err(de::Error::custom)
    }
}

/// A tag that a comment may start with, and how the comment is drawn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own in the settings file"
)]
pub struct CommentTag {
    /// A word in capitals, such as `TODO`, or a sign followed by a space,
    /// such as `!` or `?`. `//` stands for a comment opened a second time,
    /// which is how code is commented out.
    pub tag: String,
    /// What the comment is tinted in: `error`, `warning`, `success`, `info`,
    /// `accent`, `muted`, `red`, `orange`, `yellow`, `green`, `teal`, `cyan`,
    /// `blue`, `violet` or `pink`, which follow the theme, or `#rrggbb`.
    pub color: TagColor,
    /// Write the comment in bold.
    pub bold: bool,
    /// Write the comment in italics.
    pub italic: bool,
    /// Draw a line through the comment.
    pub strikethrough: bool,
    /// Give the comment a faint background of its color.
    pub background: bool,
    /// List the comments with this tag under Bookmarks, among the things
    /// left to do.
    pub list: bool,
}

impl Default for CommentTag {
    fn default() -> Self {
        Self {
            tag: String::new(),
            color: TagColor(AccentColor::Accent),
            bold: false,
            italic: false,
            strikethrough: false,
            background: false,
            list: false,
        }
    }
}

impl CommentTag {
    fn named(tag: &str, color: AccentColor) -> Self {
        Self {
            tag: tag.to_owned(),
            color: TagColor(color),
            ..Self::default()
        }
    }

    /// How the editor draws comments with this tag.
    fn accent(&self) -> AccentTag {
        AccentTag {
            tag: self.tag.clone(),
            color: self.color.0,
            bold: self.bold,
            italic: self.italic,
            strikethrough: self.strikethrough,
            background: self.background,
        }
    }
}

/// The tags there are until the settings name others: alerts and questions,
/// the things left to do, highlights, code commented out twice, notes and
/// shortcuts.
pub fn default_tags() -> Vec<CommentTag> {
    let bold = |tag: &str, color| CommentTag {
        bold: true,
        ..CommentTag::named(tag, color)
    };
    let listed = |tag: &str, color| CommentTag {
        list: true,
        ..bold(tag, color)
    };
    vec![
        bold("!", AccentColor::Error),
        bold("IMPORTANT", AccentColor::Error),
        CommentTag::named("?", AccentColor::Info),
        listed("TODO", AccentColor::Warning),
        listed("FIXME", AccentColor::Error),
        CommentTag::named("*", AccentColor::Success),
        CommentTag {
            strikethrough: true,
            ..CommentTag::named("//", AccentColor::Muted)
        },
        CommentTag::named("NOTE", AccentColor::Violet),
        CommentTag::named("HACK", AccentColor::Orange),
    ]
}

/// The tags to tint, as the editor takes them: none while the tints are off,
/// and no tag with nothing written.
pub fn accents(tags: &[CommentTag], on: bool) -> Arc<[AccentTag]> {
    if !on {
        return Arc::from([]);
    }
    tags.iter()
        .filter(|tag| !tag.tag.trim().is_empty())
        .map(|tag| AccentTag {
            tag: tag.tag.trim().to_owned(),
            ..tag.accent()
        })
        .collect()
}

/// The tags whose comments are listed as things left to do, with their colors.
pub fn listed(tags: &[CommentTag]) -> Vec<(String, AccentColor)> {
    tags.iter()
        .filter(|tag| tag.list && !tag.tag.trim().is_empty())
        .map(|tag| (tag.tag.trim().to_owned(), tag.color.0))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_tags_are_the_usual_ones_and_two_are_listed() {
        let tags = default_tags();
        let names: Vec<&str> = tags.iter().map(|tag| tag.tag.as_str()).collect();
        assert_eq!(
            names,
            [
                "!",
                "IMPORTANT",
                "?",
                "TODO",
                "FIXME",
                "*",
                "//",
                "NOTE",
                "HACK"
            ]
        );
        assert_eq!(
            listed(&tags),
            [
                ("TODO".to_owned(), AccentColor::Warning),
                ("FIXME".to_owned(), AccentColor::Error)
            ]
        );
        // The background tint is off unless it is asked for.
        assert!(tags.iter().all(|tag| !tag.background));
        let struck = tags.iter().find(|tag| tag.tag == "//").expect("a tag");
        assert!(struck.strikethrough);
    }

    #[test]
    fn a_tag_is_written_with_what_it_does_and_read_back() {
        let tag = CommentTag {
            tag: "TODO".into(),
            color: TagColor(AccentColor::Warning),
            bold: true,
            ..CommentTag::default()
        };
        let json = serde_json::to_string(&tag).expect("serializes");
        assert_eq!(
            json,
            r#"{"tag":"TODO","color":"warning","bold":true,"italic":false,"strikethrough":false,"background":false,"list":false}"#
        );
        assert_eq!(
            serde_json::from_str::<CommentTag>(&json).expect("reads"),
            tag
        );
    }

    #[test]
    fn a_tag_that_names_only_what_it_changes_keeps_the_rest_plain() {
        let tag: CommentTag =
            serde_json::from_str(r##"{"tag":"BUG","color":"#ff8800","italic":true}"##)
                .expect("reads");
        assert_eq!(tag.tag, "BUG");
        assert_eq!(
            tag.color.0,
            "#ff8800".parse::<AccentColor>().expect("a color")
        );
        assert!(tag.italic && !tag.bold && !tag.background && !tag.list);
    }

    #[test]
    fn a_color_that_is_not_one_is_refused_with_the_ones_there_are() {
        let error = serde_json::from_str::<CommentTag>(r#"{"tag":"X","color":"mauve"}"#)
            .expect_err("not a color");
        let message = error.to_string();
        assert!(
            message.contains("mauve") && message.contains("violet"),
            "{message}"
        );
        assert!(serde_json::from_str::<CommentTag>(r#"{"tag":"X","hue":"red"}"#).is_err());
    }

    #[test]
    fn the_tints_are_off_without_the_switch_and_skip_tags_with_no_text() {
        let mut tags = default_tags();
        assert!(accents(&tags, false).is_empty());
        tags.push(CommentTag::default());
        tags.push(CommentTag {
            tag: "  BUG ".into(),
            ..CommentTag::default()
        });
        let shown = accents(&tags, true);
        assert_eq!(shown.len(), default_tags().len() + 1);
        assert_eq!(shown.last().map(|tag| tag.tag.as_str()), Some("BUG"));
        let todo = shown.iter().find(|tag| tag.tag == "TODO").expect("a tag");
        assert!(todo.bold);
        assert_eq!(todo.color, AccentColor::Warning);
    }
}
