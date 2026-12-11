use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::{self, MapAccess, Visitor, value::MapAccessDeserializer};
use serde::{Deserialize, Deserializer};

use crate::color::Color;
use crate::error::ThemeError;

/// Light or dark base of a theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// Light background, dark text.
    Light,
    /// Dark background, light text.
    Dark,
}

/// Window backdrop material.
///
/// Platforms that lack a material fall back at render time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Backdrop {
    /// Plain opaque window.
    Opaque,
    /// Transparent window without blur.
    Transparent,
    /// Blurred content behind the window.
    Blurred,
    /// Windows 11 Mica.
    Mica,
    /// Windows 11 Mica Alt.
    MicaAlt,
}

/// Complete visual definition of the application.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Unique theme name, also used by `extends`.
    pub name: String,
    /// Light or dark base.
    pub appearance: Appearance,
    /// Interface colors.
    pub colors: UiColors,
    /// Syntax styles keyed by highlight class, such as `keyword`. A class a theme leaves out is
    /// drawn as the class that colored the same text before it existed (a `heading` as a
    /// `keyword`, for one), so themes written for fewer classes look as they did.
    pub syntax: BTreeMap<String, SyntaxStyle>,
    /// Typography.
    pub fonts: Fonts,
    /// Corner radii in logical pixels.
    pub radius: Radius,
    /// Window material and opacity.
    pub window: WindowStyle,
    /// The sixteen ANSI colors of the integrated terminal.
    pub terminal: TerminalColors,
    /// Accent colors of the file-type icons. Themes written before the icons
    /// existed leave it out; [`Theme::file_icon_colors`] then borrows the
    /// terminal's colors.
    #[serde(default)]
    pub file_icons: Option<FileIconColors>,
    /// Colors of merge conflicts in the editor. Themes written before conflicts were
    /// highlighted leave it out; [`Theme::merge_colors`] then tints their success, info and
    /// muted text colors.
    #[serde(default)]
    pub merge: Option<MergeColors>,
    /// Lane colors of the commit graph. Themes written before the graph existed leave it out;
    /// [`Theme::graph_colors`] then borrows the file icon colors.
    #[serde(default)]
    pub graph: Option<GraphColors>,
}

/// The colors the lanes of the commit graph are drawn in, one per lane in turn.
///
/// They are meant to be muted so that a long history reads as a calm weave, and to stay apart
/// from each other next to one another.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphColors {
    /// First lane, usually the main line.
    pub lane_1: Color,
    /// Second lane.
    pub lane_2: Color,
    /// Third lane.
    pub lane_3: Color,
    /// Fourth lane.
    pub lane_4: Color,
    /// Fifth lane.
    pub lane_5: Color,
    /// Sixth lane.
    pub lane_6: Color,
    /// Seventh lane.
    pub lane_7: Color,
    /// Eighth lane.
    pub lane_8: Color,
}

impl GraphColors {
    /// How many lane colors there are before they repeat.
    pub const COUNT: usize = 8;

    /// The lane colors in order.
    #[must_use]
    pub fn lanes(&self) -> [Color; Self::COUNT] {
        [
            self.lane_1,
            self.lane_2,
            self.lane_3,
            self.lane_4,
            self.lane_5,
            self.lane_6,
            self.lane_7,
            self.lane_8,
        ]
    }

    /// The lanes in the file icon hues, which are muted and sit together already.
    fn from_icons(icons: &FileIconColors) -> Self {
        Self {
            lane_1: icons.blue,
            lane_2: icons.green,
            lane_3: icons.violet,
            lane_4: icons.orange,
            lane_5: icons.teal,
            lane_6: icons.pink,
            lane_7: icons.yellow,
            lane_8: icons.cyan,
        }
    }
}

/// The colors of a merge conflict: the side that was checked out (current), the side being
/// merged in (incoming) and, for diff3 conflicts, the common ancestor.
///
/// Each side has a faint tint for its lines, a stronger one for its marker lines, and an opaque
/// edge color for the scrollbar. The tints are translucent so that syntax colors stay legible
/// on them, and are meant to be muted.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeColors {
    /// Lines of the current side.
    pub current: Color,
    /// The `<<<<<<<` line, and the `=======` line that ends the current side.
    pub current_header: Color,
    /// Mark of the current side on the scrollbar.
    pub current_edge: Color,
    /// Lines of the incoming side.
    pub incoming: Color,
    /// The `>>>>>>>` line.
    pub incoming_header: Color,
    /// Mark of the incoming side on the scrollbar.
    pub incoming_edge: Color,
    /// Lines of the common ancestor in a diff3 conflict.
    pub ancestor: Color,
    /// The `|||||||` line.
    pub ancestor_header: Color,
}

impl MergeColors {
    /// Alpha of the tint of a side's lines, and of its marker lines.
    const BODY_ALPHA: u8 = 0x1f;
    const HEADER_ALPHA: u8 = 0x38;

    /// Tints of the theme's own colors: green for the current side, blue for the incoming one.
    fn from_ui(colors: &UiColors) -> Self {
        let tint = |color: Color, alpha| Color::rgba(color.r, color.g, color.b, alpha);
        let (current, incoming, ancestor) = (colors.success, colors.info, colors.text_muted);
        Self {
            current: tint(current, Self::BODY_ALPHA),
            current_header: tint(current, Self::HEADER_ALPHA),
            current_edge: current,
            incoming: tint(incoming, Self::BODY_ALPHA),
            incoming_header: tint(incoming, Self::HEADER_ALPHA),
            incoming_edge: incoming,
            ancestor: tint(ancestor, Self::BODY_ALPHA),
            ancestor_header: tint(ancestor, Self::HEADER_ALPHA),
        }
    }
}

/// The accent colors file-type icons are drawn in, one per hue.
///
/// They are meant to be muted and to sit together: a language or a kind of
/// file takes one hue, and the icon keeps the calm of the line style it is
/// drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileIconColors {
    /// Java, Ruby, npm manifests, PDFs.
    pub red: Color,
    /// Rust, Swift, HTML, Cargo manifests.
    pub orange: Color,
    /// JavaScript, JSON, archives.
    pub yellow: Color,
    /// Python, shell scripts, `.env` files, spreadsheets.
    pub green: Color,
    /// Go, Markdown, READMEs, configuration.
    pub teal: Color,
    /// JSX and TSX, Docker, SQL.
    pub cyan: Color,
    /// TypeScript, C, C++, CSS, PowerShell.
    pub blue: Color,
    /// C#, Kotlin, PHP, audio and video.
    pub violet: Color,
    /// Sass, YAML, images.
    pub pink: Color,
}

impl FileIconColors {
    /// The palette read off a terminal's ANSI colors.
    fn from_terminal(terminal: &TerminalColors) -> Self {
        Self {
            red: terminal.red,
            orange: terminal.yellow,
            yellow: terminal.bright_yellow,
            green: terminal.green,
            teal: terminal.cyan,
            cyan: terminal.bright_cyan,
            blue: terminal.blue,
            violet: terminal.magenta,
            pink: terminal.bright_magenta,
        }
    }
}

/// ANSI palette of the integrated terminal; programs pick these by number.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerminalColors {
    /// ANSI color 0.
    pub black: Color,
    /// ANSI color 1.
    pub red: Color,
    /// ANSI color 2.
    pub green: Color,
    /// ANSI color 3.
    pub yellow: Color,
    /// ANSI color 4.
    pub blue: Color,
    /// ANSI color 5.
    pub magenta: Color,
    /// ANSI color 6.
    pub cyan: Color,
    /// ANSI color 7.
    pub white: Color,
    /// ANSI color 8, the bright black.
    pub bright_black: Color,
    /// ANSI color 9, the bright red.
    pub bright_red: Color,
    /// ANSI color 10, the bright green.
    pub bright_green: Color,
    /// ANSI color 11, the bright yellow.
    pub bright_yellow: Color,
    /// ANSI color 12, the bright blue.
    pub bright_blue: Color,
    /// ANSI color 13, the bright magenta.
    pub bright_magenta: Color,
    /// ANSI color 14, the bright cyan.
    pub bright_cyan: Color,
    /// ANSI color 15, the bright white.
    pub bright_white: Color,
}

impl TerminalColors {
    /// The palette in ANSI order, 0 to 15.
    pub fn ansi(&self) -> [Color; 16] {
        [
            self.black,
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
            self.white,
            self.bright_black,
            self.bright_red,
            self.bright_green,
            self.bright_yellow,
            self.bright_blue,
            self.bright_magenta,
            self.bright_cyan,
            self.bright_white,
        ]
    }
}

/// Interface colors.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiColors {
    /// Window background behind all panels.
    pub background: Color,
    /// Panels and other raised regions.
    pub surface: Color,
    /// Popovers, menus and dialogs.
    pub elevated_surface: Color,
    /// Default border.
    pub border: Color,
    /// Border of the focused element.
    pub border_focused: Color,
    /// Primary text.
    pub text: Color,
    /// Secondary text such as hints and labels.
    pub text_muted: Color,
    /// Text of disabled controls.
    pub text_disabled: Color,
    /// Brand and primary action color.
    pub accent: Color,
    /// Text drawn on top of `accent`.
    pub accent_foreground: Color,
    /// Overlay for hovered elements.
    pub hover: Color,
    /// Overlay for pressed or selected elements.
    pub active: Color,
    /// Selected text and list items.
    pub selection: Color,
    /// Errors and destructive actions.
    pub error: Color,
    /// Warnings.
    pub warning: Color,
    /// Success states.
    pub success: Color,
    /// Informational messages.
    pub info: Color,
    /// Title bar background.
    pub titlebar_background: Color,
    /// Status bar background.
    pub statusbar_background: Color,
    /// Sidebar background.
    pub sidebar_background: Color,
    /// Background of the active tab.
    pub tab_active_background: Color,
    /// Background of inactive tabs.
    pub tab_inactive_background: Color,
    /// Editor text area background.
    pub editor_background: Color,
    /// Editor default text.
    pub editor_foreground: Color,
    /// Line numbers in the gutter.
    pub editor_line_number: Color,
    /// Line number of the cursor line.
    pub editor_active_line_number: Color,
    /// Highlight of the cursor line.
    pub editor_active_line_background: Color,
    /// Text cursor.
    pub cursor: Color,
    /// Scrollbar thumb.
    pub scrollbar_thumb: Color,
}

/// The highlight classes a theme's `[syntax]` table styles, each with what it colors and, after
/// "else", the class whose style it takes when the theme leaves it out. The language crate's
/// `Highlight` is the list the editor paints with; a test of the editor keeps the two the same.
pub const SYNTAX_CLASSES: &[(&str, &str)] = &[
    ("keyword", "Reserved words and `self`."),
    ("string", "String and character literals."),
    ("comment", "Comments."),
    ("function", "Function, method and macro names."),
    ("type", "Types, traits, namespaces and modules."),
    ("constant", "Named constants, booleans and `null`."),
    ("number", "Numeric literals."),
    ("variable", "Variables and parameters."),
    ("property", "Fields, object keys and similar members."),
    ("operator", "Operators."),
    ("punctuation", "Brackets and delimiters."),
    ("attribute", "Attributes, decorators, lifetimes and labels."),
    ("tag", "Markup tags."),
    (
        "heading",
        "Titles of Markdown and similar markup. Else `keyword`.",
    ),
    (
        "link",
        "The text of a link or reference in markup. Else `function`.",
    ),
    (
        "link_url",
        "The address a link points to. Else `link`, and when that is left out `attribute`.",
    ),
    (
        "emphasis",
        "Emphasized (italic) text in markup. Else `type`.",
    ),
    (
        "strong",
        "Strongly emphasized (bold) text in markup. Else `constant`.",
    ),
    (
        "code",
        "Code in markup: spans, indented blocks and fenced blocks without a known language. Else `string`.",
    ),
    (
        "quote",
        "Quoted passages of markup. Else the editor's text color.",
    ),
    (
        "string_escape",
        "Escape sequences in strings and markup. Else `constant`.",
    ),
    ("regex", "Regular expression literals. Else `string`."),
    ("comment_doc", "Documentation comments. Else `comment`."),
];

/// Style of one syntax capture.
///
/// Written either as a bare color string or as a table.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SyntaxStyle {
    /// Text color; `None` keeps the editor foreground.
    pub color: Option<Color>,
    /// Italic text.
    pub italic: bool,
    /// Bold text.
    pub bold: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SyntaxStyleTable {
    #[serde(default)]
    color: Option<Color>,
    #[serde(default)]
    italic: bool,
    #[serde(default)]
    bold: bool,
}

impl JsonSchema for SyntaxStyle {
    fn schema_name() -> Cow<'static, str> {
        "SyntaxStyle".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let shorthand = generator.subschema_for::<Color>();
        let table = generator.subschema_for::<SyntaxStyleTable>();
        json_schema!({ "anyOf": [shorthand, table] })
    }
}

impl<'de> Deserialize<'de> for SyntaxStyle {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StyleVisitor;

        impl<'de> Visitor<'de> for StyleVisitor {
            type Value = SyntaxStyle;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a color string or a table with `color`, `italic` and `bold`")
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<SyntaxStyle, E> {
                let color = v.parse().map_err(E::custom)?;
                Ok(SyntaxStyle {
                    color: Some(color),
                    italic: false,
                    bold: false,
                })
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<SyntaxStyle, A::Error> {
                let table = SyntaxStyleTable::deserialize(MapAccessDeserializer::new(map))?;
                Ok(SyntaxStyle {
                    color: table.color,
                    italic: table.italic,
                    bold: table.bold,
                })
            }
        }

        deserializer.deserialize_any(StyleVisitor)
    }
}

/// The largest corner radius a theme may ask for, in logical pixels.
const MAX_RADIUS: f32 = 64.0;

/// Typography.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    /// Interface font family; `system-ui` selects the platform interface font.
    pub ui_family: String,
    /// Interface font size in logical pixels.
    pub ui_size: f32,
    /// Editor font family; `monospace` selects the platform monospace font.
    pub editor_family: String,
    /// Editor font size in logical pixels.
    pub editor_size: f32,
    /// Editor line height as a multiple of the editor font size.
    pub editor_line_height: f32,
}

/// Corner radii in logical pixels.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Radius {
    /// Small controls such as tabs and inputs.
    pub small: f32,
    /// Buttons and menus.
    pub medium: f32,
    /// Panels and dialogs.
    pub large: f32,
}

/// Window material and opacity.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WindowStyle {
    /// Backdrop material.
    pub backdrop: Backdrop,
    /// Window opacity from 0.0 to 1.0.
    pub opacity: f32,
}

impl Theme {
    /// The accent colors of file-type icons: the theme's own, or ones taken
    /// from its terminal colors when it defines none.
    pub fn file_icon_colors(&self) -> FileIconColors {
        self.file_icons
            .unwrap_or_else(|| FileIconColors::from_terminal(&self.terminal))
    }

    /// The colors of merge conflicts: the theme's own, or tints of its success, info and muted
    /// text colors when it defines none.
    pub fn merge_colors(&self) -> MergeColors {
        self.merge
            .unwrap_or_else(|| MergeColors::from_ui(&self.colors))
    }

    /// The colors of the commit graph's lanes: the theme's own, or the file icon colors when it
    /// defines none.
    pub fn graph_colors(&self) -> GraphColors {
        self.graph
            .unwrap_or_else(|| GraphColors::from_icons(&self.file_icon_colors()))
    }

    /// The style for a highlight class: the first of `keys`, its own and then the ones it falls
    /// back to (see `Highlight::theme_keys` in the language crate), that the theme sets.
    pub fn syntax_style(&self, keys: &[&str]) -> Option<&SyntaxStyle> {
        keys.iter().find_map(|key| self.syntax.get(*key))
    }

    /// Parses a standalone theme that does not use `extends`.
    pub fn from_toml(source: &str) -> Result<Self, ThemeError> {
        Self::validated(toml::from_str(source)?)
    }

    pub(crate) fn from_table(table: toml::Table) -> Result<Self, ThemeError> {
        Self::validated(table.try_into()?)
    }

    fn validated(theme: Self) -> Result<Self, ThemeError> {
        let opacity = theme.window.opacity;
        if !(0.0..=1.0).contains(&opacity) {
            return Err(ThemeError::InvalidOpacity(opacity));
        }
        // The ranges the settings that override these are kept to. A size that is not a number, or
        // is far outside what text can be laid out at, is not a size to draw the window with.
        let numbers = [
            ("fonts.ui_size", theme.fonts.ui_size, 8.0, 32.0),
            ("fonts.editor_size", theme.fonts.editor_size, 6.0, 72.0),
            (
                "fonts.editor_line_height",
                theme.fonts.editor_line_height,
                1.0,
                3.0,
            ),
            ("radius.small", theme.radius.small, 0.0, MAX_RADIUS),
            ("radius.medium", theme.radius.medium, 0.0, MAX_RADIUS),
            ("radius.large", theme.radius.large, 0.0, MAX_RADIUS),
        ];
        for (name, value, min, max) in numbers {
            if !(min..=max).contains(&value) {
                return Err(ThemeError::OutOfRange {
                    name,
                    value,
                    min,
                    max,
                });
            }
        }
        Ok(theme)
    }
}
