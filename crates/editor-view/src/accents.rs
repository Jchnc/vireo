//! Comment accents: comments that start with a tag, such as `TODO`, `FIXME`
//! or `!`, are tinted in the color of the tag.
//!
//! Which text is a comment is the syntax tree's to say: the accents read the
//! comment spans the highlighter already found for a row, join the ones that
//! touch, and look at how each run begins. That happens once for each row
//! that is shaped, never per frame, and only for rows that have a comment.

use std::fmt;
use std::ops::Range;
use std::str::FromStr;
use std::sync::Arc;

use vireo_editor_core::Buffer;
use vireo_language::{CommentSyntax, Highlight, HighlightSpan, tag_at};
use vireo_theme::{Color, Theme};
use vireo_ui::color;
use vireo_ui::gpui::{Hsla, StrikethroughStyle, px};

/// How much of a comment is read to find its tag, in bytes: a tag is the
/// first thing in it.
const HEAD_BYTES: usize = 128;

/// The contrast an accent keeps with the editor's background at least, as a
/// text; a tint that would fade into the page is moved toward the text color.
const MIN_CONTRAST: f32 = 3.0;

/// How much of the tag's color the background tint of a tag has.
const BACKGROUND_OPACITY: f32 = 0.14;

/// How thick the line through a struck comment is.
const STRIKE_THICKNESS: f32 = 1.0;

/// A color a tag is tinted in: one of the theme's, so that it suits light and
/// dark themes alike, or a fixed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentColor {
    /// The theme's color of errors.
    Error,
    /// The theme's color of warnings.
    Warning,
    /// The theme's color of what went well.
    Success,
    /// The theme's color of information.
    Info,
    /// The theme's accent.
    Accent,
    /// The theme's muted text.
    Muted,
    /// The red of the theme's icons.
    Red,
    /// The orange of the theme's icons.
    Orange,
    /// The yellow of the theme's icons.
    Yellow,
    /// The green of the theme's icons.
    Green,
    /// The teal of the theme's icons.
    Teal,
    /// The cyan of the theme's icons.
    Cyan,
    /// The blue of the theme's icons.
    Blue,
    /// The violet of the theme's icons.
    Violet,
    /// The pink of the theme's icons.
    Pink,
    /// A color of the person's own, whatever the theme.
    Fixed(Color),
}

/// The colors that are called by name, as they are written.
const NAMES: [(&str, AccentColor); 15] = [
    ("error", AccentColor::Error),
    ("warning", AccentColor::Warning),
    ("success", AccentColor::Success),
    ("info", AccentColor::Info),
    ("accent", AccentColor::Accent),
    ("muted", AccentColor::Muted),
    ("red", AccentColor::Red),
    ("orange", AccentColor::Orange),
    ("yellow", AccentColor::Yellow),
    ("green", AccentColor::Green),
    ("teal", AccentColor::Teal),
    ("cyan", AccentColor::Cyan),
    ("blue", AccentColor::Blue),
    ("violet", AccentColor::Violet),
    ("pink", AccentColor::Pink),
];

impl AccentColor {
    /// The color in `theme`.
    pub fn resolve(self, theme: &Theme) -> Color {
        let ui = &theme.colors;
        let icons = theme.file_icon_colors();
        match self {
            Self::Error => ui.error,
            Self::Warning => ui.warning,
            Self::Success => ui.success,
            Self::Info => ui.info,
            Self::Accent => ui.accent,
            Self::Muted => ui.text_muted,
            Self::Red => icons.red,
            Self::Orange => icons.orange,
            Self::Yellow => icons.yellow,
            Self::Green => icons.green,
            Self::Teal => icons.teal,
            Self::Cyan => icons.cyan,
            Self::Blue => icons.blue,
            Self::Violet => icons.violet,
            Self::Pink => icons.pink,
            Self::Fixed(color) => color,
        }
    }
}

impl AccentColor {
    /// The color in `theme` as it reads on `page`, in `text` that is the
    /// color of text there: a tint that would fade into the page is moved
    /// toward the text color.
    pub fn on(self, theme: &Theme, page: Color, text: Color) -> Hsla {
        Hsla::from(color(legible(self.resolve(theme), page, text)))
    }
}

impl FromStr for AccentColor {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.starts_with('#') {
            return text
                .parse()
                .map(Self::Fixed)
                .map_err(|error: vireo_theme::ParseColorError| error.to_string());
        }
        NAMES
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(text))
            .map(|(_, color)| *color)
            .ok_or_else(|| {
                let names: Vec<&str> = NAMES.iter().map(|(name, _)| *name).collect();
                format!(
                    "unknown color {text:?}: use #rrggbb or one of {}",
                    names.join(", ")
                )
            })
    }
}

impl fmt::Display for AccentColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fixed(color) => write!(f, "{color}"),
            named => {
                let (name, _) = NAMES
                    .iter()
                    .find(|(_, color)| color == named)
                    .expect("every named color is listed");
                f.write_str(name)
            }
        }
    }
}

/// A tag and how a comment that starts with it is drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each switch is a setting of its own"
)]
pub struct AccentTag {
    /// The word or sign, as it is written in the comment. `//` stands for a
    /// comment opened a second time, which is how code is commented out.
    pub tag: String,
    /// What the comment is tinted in.
    pub color: AccentColor,
    /// Whether the comment is written in bold.
    pub bold: bool,
    /// Whether it is written in italics.
    pub italic: bool,
    /// Whether a line is drawn through it.
    pub strikethrough: bool,
    /// Whether the comment also has a faint background of its color.
    pub background: bool,
}

impl AsRef<str> for AccentTag {
    fn as_ref(&self) -> &str {
        &self.tag
    }
}

/// How a tag is drawn in the colors of one theme. It names its tag, so that a
/// change of the tags that only renames one is a change of style, which has
/// the rows shaped again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AccentRun {
    pub tag: String,
    pub color: Hsla,
    pub bold: bool,
    pub italic: bool,
    pub strikethrough: Option<StrikethroughStyle>,
    pub background: Option<Hsla>,
}

/// The tags drawn in `theme`, in the order they were given.
pub(crate) fn resolve(tags: &[AccentTag], theme: &Theme) -> Arc<[AccentRun]> {
    let page = theme.colors.editor_background;
    let text = theme.colors.editor_foreground;
    tags.iter()
        .map(|tag| {
            let color = tag.color.on(theme, page, text);
            AccentRun {
                tag: tag.tag.clone(),
                color,
                bold: tag.bold,
                italic: tag.italic,
                strikethrough: tag.strikethrough.then(|| StrikethroughStyle {
                    thickness: px(STRIKE_THICKNESS),
                    color: None,
                }),
                background: tag.background.then(|| color.opacity(BACKGROUND_OPACITY)),
            }
        })
        .collect()
}

/// `tint`, moved toward `text` until it can be read on `page`.
fn legible(tint: Color, page: Color, text: Color) -> Color {
    let mut tint = tint;
    for _ in 0..10 {
        if tint.contrast(page) >= MIN_CONTRAST {
            break;
        }
        tint = tint.mix(text, 0.1);
    }
    tint
}

/// A run of a row's comment that starts with a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowAccent {
    /// The comment's bytes in the row.
    pub range: Range<usize>,
    /// Index of its tag.
    pub tag: usize,
}

/// The comments of `row` that start with a tag of `tags`, by the comment
/// spans among `highlights`, which are in bytes of the row.
pub(crate) fn of_row(
    buffer: &Buffer,
    row: usize,
    highlights: &[HighlightSpan],
    syntax: &CommentSyntax<'_>,
    tags: &[AccentTag],
) -> Vec<RowAccent> {
    let line = buffer.line(row);
    comment_runs(highlights)
        .into_iter()
        .filter_map(|run| {
            let end = run.end.min(run.start + HEAD_BYTES).min(line.len_bytes());
            // A cut inside a character reads up to the character before.
            let end = line.char_to_byte(line.byte_to_char(end));
            let head = line.get_byte_slice(run.start..end)?.to_string();
            let found = tag_at(&head, syntax, tags)?;
            Some(RowAccent {
                range: run,
                tag: found.tag,
            })
        })
        .collect()
}

/// The comment spans, documentation comments among them, joined where they touch, which is how a
/// comment the grammar splits in pieces, such as one with a documentation node inside, is read
/// whole.
fn comment_runs(highlights: &[HighlightSpan]) -> Vec<Range<usize>> {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for span in highlights
        .iter()
        .filter(|span| matches!(span.highlight, Highlight::Comment | Highlight::CommentDoc))
    {
        match runs.last_mut() {
            Some(last) if last.end == span.range.start => last.end = span.range.end,
            _ => runs.push(span.range.clone()),
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use vireo_theme::{Appearance, ThemeRegistry};

    use super::*;

    fn span(range: Range<usize>, highlight: Highlight) -> HighlightSpan {
        HighlightSpan { range, highlight }
    }

    fn tag(text: &str) -> AccentTag {
        AccentTag {
            tag: text.to_owned(),
            color: AccentColor::Warning,
            bold: false,
            italic: false,
            strikethrough: false,
            background: false,
        }
    }

    fn theme(appearance: Appearance) -> Arc<Theme> {
        Arc::clone(ThemeRegistry::with_builtins().default_for(appearance))
    }

    #[test]
    fn comments_that_touch_are_one_run() {
        let spans = [
            span(0..3, Highlight::Keyword),
            span(4..9, Highlight::Comment),
            span(9..12, Highlight::Comment),
            span(14..16, Highlight::Comment),
        ];
        assert_eq!(comment_runs(&spans), [4..12, 14..16]);
        assert_eq!(comment_runs(&spans[..1]), Vec::<Range<usize>>::new());
    }

    #[test]
    fn a_documentation_comment_is_read_with_the_comment_around_it() {
        let spans = [
            span(0..3, Highlight::Comment),
            span(3..12, Highlight::CommentDoc),
        ];
        assert_eq!(comment_runs(&spans), vec![0..12]);
    }

    #[test]
    fn the_row_of_a_tagged_comment_is_tinted_from_its_opener() {
        let buffer = Buffer::new("let x = 1; // TODO: more\nlet y = 2; // plain\n");
        let syntax = CommentSyntax::from_openers(["//"]);
        let tags = [tag("FIXME"), tag("TODO")];
        let first = [span(11..24, Highlight::Comment)];
        assert_eq!(
            of_row(&buffer, 0, &first, &syntax, &tags),
            [RowAccent {
                range: 11..24,
                tag: 1
            }]
        );
        let second = [span(11..21, Highlight::Comment)];
        assert_eq!(
            of_row(&buffer, 1, &second, &syntax, &tags),
            Vec::<RowAccent>::new()
        );
        // Without a comment there is nothing to read.
        assert_eq!(
            of_row(&buffer, 0, &[], &syntax, &tags),
            Vec::<RowAccent>::new()
        );
    }

    #[test]
    fn a_comment_cut_inside_a_character_is_still_read() {
        let text = format!("// TODO {}\n", "é".repeat(100));
        let buffer = Buffer::new(&text);
        let syntax = CommentSyntax::from_openers(["//"]);
        let spans = [span(0..text.len() - 1, Highlight::Comment)];
        let found = of_row(&buffer, 0, &spans, &syntax, &[tag("TODO")]);
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn colors_are_read_by_name_or_as_hex_and_written_back() {
        for (name, color) in NAMES {
            assert_eq!(name.parse(), Ok(color));
            assert_eq!(color.to_string(), name);
        }
        assert_eq!(" Violet ".parse(), Ok(AccentColor::Violet));
        let fixed: AccentColor = "#ff8800".parse().expect("a color");
        assert_eq!(fixed, AccentColor::Fixed(Color::rgb(0xff, 0x88, 0x00)));
        assert_eq!(fixed.to_string(), "#ff8800");
        assert!("mauve".parse::<AccentColor>().is_err());
        assert!("#12".parse::<AccentColor>().is_err());
        let message = "mauve".parse::<AccentColor>().expect_err("not a color");
        assert!(message.contains("violet"), "{message}");
    }

    #[test]
    fn a_named_color_follows_the_theme() {
        let (dark, light) = (theme(Appearance::Dark), theme(Appearance::Light));
        assert_eq!(AccentColor::Error.resolve(&dark), dark.colors.error);
        assert_eq!(AccentColor::Error.resolve(&light), light.colors.error);
        assert_ne!(
            AccentColor::Warning.resolve(&dark),
            AccentColor::Warning.resolve(&light)
        );
        assert_eq!(
            AccentColor::Violet.resolve(&dark),
            dark.file_icon_colors().violet
        );
        let fixed = AccentColor::Fixed(Color::rgb(1, 2, 3));
        assert_eq!(fixed.resolve(&dark), Color::rgb(1, 2, 3));
    }

    #[test]
    fn every_color_can_be_read_on_the_page_of_both_themes() {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let theme = theme(appearance);
            let page = theme.colors.editor_background;
            for (name, color) in NAMES {
                let shown = legible(color.resolve(&theme), page, theme.colors.editor_foreground);
                assert!(shown.contrast(page) >= MIN_CONTRAST, "{name}");
            }
        }
    }

    #[test]
    fn a_tint_that_fades_into_the_page_moves_toward_the_text() {
        let page = Color::rgb(255, 255, 255);
        let text = Color::rgb(0, 0, 0);
        let washed = Color::rgb(250, 250, 200);
        let shown = legible(washed, page, text);
        assert!(shown.contrast(page) >= MIN_CONTRAST);
        // A tint that can be read is left as it is.
        let dark = Color::rgb(150, 20, 20);
        assert_eq!(legible(dark, page, text), dark);
    }

    #[test]
    fn a_tag_is_drawn_with_the_styles_it_asks_for() {
        let theme = theme(Appearance::Dark);
        let plain = tag("TODO");
        let styled = AccentTag {
            bold: true,
            italic: true,
            strikethrough: true,
            background: true,
            ..tag("//")
        };
        let runs = resolve(&[plain, styled], &theme);
        assert_eq!(runs.len(), 2);
        assert!(!runs[0].bold && !runs[0].italic);
        assert!(runs[0].strikethrough.is_none() && runs[0].background.is_none());
        assert!(runs[1].bold && runs[1].italic);
        assert!(runs[1].strikethrough.is_some());
        let background = runs[1].background.expect("a tint");
        assert!(background.a < 0.5);
    }
}
