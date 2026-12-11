//! The contributions of API version 1 an extension declares in its manifest:
//! permissions, key bindings, menu items, status bar items and settings.
//! Vireo reads them without running any script.

use std::borrow::Cow;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

/// The extension API version this build of Vireo implements.
pub const API_VERSION: u32 = 1;

/// Something an extension must ask for before the API behind it exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "String")]
pub enum Permission {
    /// `vireo.http`: requests to servers on the network.
    Network,
    /// Reading files outside the open folders with `vireo.workspace`.
    FilesOutsideProject,
    /// `vireo.process`: starting programs; also terminals, which run them, and tasks.
    Process,
    /// Creating, changing, moving and deleting files in the open folders.
    FilesWrite,
    /// `vireo.webview`: showing web content of the extension's own in a tab.
    Webview,
    /// `vireo.clipboard.read`: what is on the clipboard, which can be a password.
    ClipboardRead,
}

impl Permission {
    /// Every permission, in the order they are listed to people.
    pub const ALL: [Self; 6] = [
        Self::Network,
        Self::FilesOutsideProject,
        Self::Process,
        Self::FilesWrite,
        Self::Webview,
        Self::ClipboardRead,
    ];

    /// The name used in `extension.toml`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Network => "network",
            Self::FilesOutsideProject => "files:outside-project",
            Self::Process => "process",
            Self::FilesWrite => "files:write",
            Self::Webview => "webview",
            Self::ClipboardRead => "clipboard:read",
        }
    }

    /// What granting it allows, as one sentence for an install prompt.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Network => "Send and receive data over the network.",
            Self::FilesOutsideProject => "Read and change files outside the folders you have open.",
            Self::Process => {
                "Run programs on this computer: in terminals, in tasks, as language servers and as debug adapters."
            }
            Self::FilesWrite => {
                "Create, change, move and delete files in the folders you have open."
            }
            Self::Webview => "Show web pages of its own in a tab.",
            Self::ClipboardRead => "Read what you have copied to the clipboard.",
        }
    }
}

impl JsonSchema for Permission {
    fn schema_name() -> Cow<'static, str> {
        "Permission".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let permissions: Vec<_> = Self::ALL
            .iter()
            .map(|permission| {
                serde_json::json!({
                    "const": permission.name(),
                    "description": permission.describe(),
                })
            })
            .collect();
        json_schema!({
            "description": "Something the extension must ask for before the API behind it exists.",
            "oneOf": permissions,
        })
    }
}

impl TryFrom<String> for Permission {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|permission| permission.name() == value)
            .ok_or_else(|| {
                let known: Vec<&str> = Self::ALL.iter().map(|p| p.name()).collect();
                format!(
                    "unknown permission `{value}`; expected one of `{}`",
                    known.join("`, `")
                )
            })
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One term of a [`When`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Condition {
    /// A text editor has the focus.
    Editor,
    /// The file in the editor is in this language (compared ignoring case).
    Language(String),
}

/// Where a contribution applies: terms joined with `&&`, all of which must
/// hold. `editor` and `language:<name>` are the terms API version 1 has.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct When(pub Vec<Condition>);

impl When {
    /// Whether the terms hold for an editor in `language`; `editor` is whether
    /// an editor has the focus.
    pub fn holds(&self, editor: bool, language: Option<&str>) -> bool {
        self.0.iter().all(|condition| match condition {
            Condition::Editor => editor,
            Condition::Language(wanted) => {
                language.is_some_and(|actual| actual.eq_ignore_ascii_case(wanted))
            }
        })
    }
}

impl JsonSchema for When {
    fn schema_name() -> Cow<'static, str> {
        "When".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "string",
            "description": "Where the contribution applies: `editor` (a text editor has the focus)                 and `language:<name>` (the file is in that language), joined with `&&`.",
            "examples": ["editor", "editor && language:rust"],
        })
    }
}

impl TryFrom<String> for When {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        let mut terms = Vec::new();
        for term in value.split("&&").map(str::trim) {
            terms.push(match term.split_once(':') {
                None if term == "editor" => Condition::Editor,
                Some(("language", name)) if !name.trim().is_empty() => {
                    Condition::Language(name.trim().to_owned())
                }
                _ => {
                    return Err(format!(
                        "unknown condition `{term}`; expected `editor` or `language:<name>`, \
                         joined with `&&`"
                    ));
                }
            });
        }
        Ok(Self(terms))
    }
}

/// A key combination that runs one of the extension's commands, or one of Vireo's.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeybindingContribution {
    /// Keystrokes as Vireo writes them: `ctrl-alt-w`, or `ctrl-k ctrl-w` for a chord.
    pub key: String,
    /// Id of a command the extension declares, or of one of Vireo's, such as `vireo.file.save`.
    pub command: String,
    /// Limits where the binding applies.
    #[serde(default)]
    pub when: Option<When>,
}

/// The places a menu item can be added to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MenuPlace {
    /// The menu of the right mouse button in an editor.
    Editor,
    /// The menu of a file in the explorer.
    ExplorerFile,
    /// The menu of a folder in the explorer.
    ExplorerFolder,
    /// The menu of a tab.
    Tab,
}

/// A command added to a context menu, titled as the command is.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MenuContribution {
    /// The menu the item joins.
    pub place: MenuPlace,
    /// Id of a command the extension declares, or of one of Vireo's, such as `vireo.file.save`.
    pub command: String,
    /// Limits when the item is listed; the language is the one of the file
    /// the menu is about.
    #[serde(default)]
    pub when: Option<When>,
}

/// An item of the status bar that exists as soon as Vireo starts, before the
/// script does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusItemContribution {
    /// Name the script updates it by with `vireo.window.set_status`.
    pub id: String,
    /// Text shown until the script sets another.
    #[serde(default)]
    pub text: String,
    /// Name of a Lucide icon drawn before the text.
    #[serde(default)]
    pub icon: Option<String>,
    /// Shown while the pointer rests on the item.
    #[serde(default)]
    pub tooltip: Option<String>,
    /// Id of a command the extension declares, or of one of Vireo's, run when the item is clicked.
    #[serde(default)]
    pub command: Option<String>,
    /// Limits when the item is listed.
    #[serde(default)]
    pub when: Option<When>,
}

/// The kind of value a setting holds and the constraints on it.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingKind {
    /// On or off.
    Bool {
        /// Value until the person sets one.
        default: bool,
    },
    /// A number, whole when the default is written without a fraction.
    Number {
        /// Value until the person sets one.
        default: f64,
        /// Smallest accepted value.
        min: Option<f64>,
        /// Largest accepted value.
        max: Option<f64>,
        /// Whether only whole numbers are accepted.
        whole: bool,
    },
    /// Free text.
    Text {
        /// Value until the person sets one.
        default: String,
    },
    /// One of a fixed list of names.
    Choice {
        /// The accepted values, in the order they are listed.
        options: Vec<String>,
        /// Value until the person sets one; one of `options`.
        default: String,
    },
}

/// A typed setting of the extension, edited in Vireo's settings and read by
/// the script.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(try_from = "RawSetting")]
#[schemars(with = "RawSetting")]
pub struct SettingContribution {
    /// Name in the settings file and for the script: lowercase letters, digits and `_`.
    pub key: String,
    /// Name shown on the row; the key, spelled out, when unset.
    pub title: String,
    /// One line telling what the setting does.
    pub description: String,
    /// The type, default and limits.
    pub kind: SettingKind,
}

impl SettingContribution {
    /// The JSON value the setting has until the person sets one.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a whole number setting holds what its manifest wrote as an integer"
    )]
    pub fn default_value(&self) -> serde_json::Value {
        match &self.kind {
            SettingKind::Bool { default } => (*default).into(),
            SettingKind::Number {
                default,
                whole: true,
                ..
            } => (*default as i64).into(),
            SettingKind::Number { default, .. } => (*default).into(),
            SettingKind::Text { default } | SettingKind::Choice { default, .. } => {
                default.as_str().into()
            }
        }
    }

    /// Whether `value` is one the setting accepts.
    pub fn accepts(&self, value: &serde_json::Value) -> bool {
        match (&self.kind, value) {
            (SettingKind::Bool { .. }, serde_json::Value::Bool(_))
            | (SettingKind::Text { .. }, serde_json::Value::String(_)) => true,
            (
                SettingKind::Number {
                    min, max, whole, ..
                },
                serde_json::Value::Number(number),
            ) => number.as_f64().is_some_and(|number| {
                min.is_none_or(|min| number >= min)
                    && max.is_none_or(|max| number <= max)
                    && (!whole || number.fract() == 0.0)
            }),
            (SettingKind::Choice { options, .. }, serde_json::Value::String(text)) => {
                options.contains(text)
            }
            _ => false,
        }
    }
}

/// A setting as `extension.toml` writes it, which is also what the schema of
/// the manifest describes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "Setting")]
struct RawSetting {
    /// Name in the settings file and for the script: lowercase letters,
    /// digits and `_`, starting with a letter.
    key: String,
    /// What the setting holds: `bool`, `number`, `string` or `enum`.
    #[serde(rename = "type")]
    #[schemars(schema_with = "setting_type")]
    kind: String,
    /// Name shown on the row; the key, spelled out, when unset.
    #[serde(default)]
    title: Option<String>,
    /// One line telling what the setting does.
    #[serde(default)]
    description: String,
    /// Value until the person sets one: `false` for a bool, `0` for a number,
    /// an empty string for a string and the first option for an enum.
    #[serde(default)]
    #[schemars(schema_with = "setting_value")]
    default: Option<toml::Value>,
    /// Smallest accepted value of a number.
    #[serde(default)]
    #[schemars(schema_with = "setting_number")]
    min: Option<toml::Value>,
    /// Largest accepted value of a number.
    #[serde(default)]
    #[schemars(schema_with = "setting_number")]
    max: Option<toml::Value>,
    /// The accepted values of an enum, in the order they are listed.
    #[serde(default)]
    options: Vec<String>,
}

fn setting_type(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "What the setting holds.",
        "oneOf": [
            {"const": "bool", "description": "On or off."},
            {"const": "number", "description": "A number; whole when its default and limits are written without a fraction."},
            {"const": "string", "description": "Free text."},
            {"const": "enum", "description": "One of the names in `options`."}
        ]
    })
}

fn setting_value(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["boolean", "number", "string"]})
}

fn setting_number(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "number"})
}

impl TryFrom<RawSetting> for SettingContribution {
    type Error = String;

    fn try_from(raw: RawSetting) -> Result<Self, String> {
        let key = raw.key;
        let valid_key = key.starts_with(|c: char| c.is_ascii_lowercase())
            && key
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
        if !valid_key {
            return Err(format!(
                "setting key `{key}` is invalid: start with a lowercase letter and use only \
                 lowercase letters, digits and `_`"
            ));
        }
        let wrong = |what: &str| format!("setting `{key}`: {what}");
        #[expect(
            clippy::cast_precision_loss,
            reason = "limits and defaults of a setting are small"
        )]
        let number = |value: &toml::Value| match value {
            toml::Value::Integer(number) => Some(*number as f64),
            toml::Value::Float(number) => Some(*number),
            _ => None,
        };
        let kind = match raw.kind.as_str() {
            "bool" => SettingKind::Bool {
                default: match raw.default {
                    None => false,
                    Some(toml::Value::Boolean(value)) => value,
                    Some(_) => return Err(wrong("`default` must be true or false")),
                },
            },
            "number" => {
                let default = match &raw.default {
                    None => 0.0,
                    Some(value) => {
                        number(value).ok_or_else(|| wrong("`default` must be a number"))?
                    }
                };
                let limit = |name: &str, value: &Option<toml::Value>| match value {
                    None => Ok(None),
                    Some(value) => number(value)
                        .map(Some)
                        .ok_or_else(|| wrong(&format!("`{name}` must be a number"))),
                };
                let (min, max) = (limit("min", &raw.min)?, limit("max", &raw.max)?);
                if min.zip(max).is_some_and(|(min, max)| min > max) {
                    return Err(wrong("`min` is larger than `max`"));
                }
                if min.is_some_and(|min| default < min) || max.is_some_and(|max| default > max) {
                    return Err(wrong("`default` is outside `min` and `max`"));
                }
                let whole = [&raw.default, &raw.min, &raw.max]
                    .into_iter()
                    .flatten()
                    .all(toml::Value::is_integer);
                SettingKind::Number {
                    default,
                    min,
                    max,
                    whole,
                }
            }
            "string" => SettingKind::Text {
                default: match raw.default {
                    None => String::new(),
                    Some(toml::Value::String(value)) => value,
                    Some(_) => return Err(wrong("`default` must be a string")),
                },
            },
            "enum" => {
                if raw.options.is_empty() {
                    return Err(wrong("an enum needs a non-empty list of `options`"));
                }
                let default = match raw.default {
                    None => raw.options[0].clone(),
                    Some(toml::Value::String(value)) if raw.options.contains(&value) => value,
                    Some(_) => return Err(wrong("`default` must be one of `options`")),
                };
                SettingKind::Choice {
                    options: raw.options,
                    default,
                }
            }
            other => {
                return Err(wrong(&format!(
                    "unknown type `{other}`; expected `bool`, `number`, `string` or `enum`"
                )));
            }
        };
        let title = raw.title.filter(|title| !title.trim().is_empty());
        Ok(Self {
            title: title.unwrap_or_else(|| spell_out(&key)),
            key,
            description: raw.description,
            kind,
        })
    }
}

/// `daily_goal` as `Daily goal`.
fn spell_out(key: &str) -> String {
    let mut text = key.replace('_', " ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

/// Lexical check of a keystroke list: modifiers `ctrl`, `alt`, `shift`,
/// `cmd` or `win` followed by a key, joined with `-`; chords are separated by
/// spaces.
pub(crate) fn check_keystrokes(keys: &str) -> Result<(), String> {
    let invalid = || {
        format!(
            "key binding `{keys}` is invalid: write modifiers and a key joined with `-`, such as \
             `ctrl-alt-w`, and separate the keystrokes of a chord with spaces"
        )
    };
    if keys.trim().is_empty() {
        return Err(invalid());
    }
    for stroke in keys.split_whitespace() {
        let mut parts: Vec<&str> = stroke.split('-').collect();
        // `ctrl--` binds the minus key.
        if stroke.ends_with("--") || stroke == "-" {
            parts.pop();
            parts.pop();
            parts.push("-");
        }
        let Some((key, modifiers)) = parts.split_last() else {
            return Err(invalid());
        };
        let known = |m: &&str| matches!(*m, "ctrl" | "alt" | "shift" | "cmd" | "win" | "secondary");
        if key.is_empty() || !modifiers.iter().all(known) {
            return Err(invalid());
        }
    }
    Ok(())
}
