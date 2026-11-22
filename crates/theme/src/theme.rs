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
    /// Syntax styles keyed by tree-sitter capture name, such as `keyword`.
    pub syntax: BTreeMap<String, SyntaxStyle>,
    /// Typography.
    pub fonts: Fonts,
    /// Corner radii in logical pixels.
    pub radius: Radius,
    /// Window material and opacity.
    pub window: WindowStyle,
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
        Ok(theme)
    }
}
