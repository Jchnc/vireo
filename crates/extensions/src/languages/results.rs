//! What providers answer, checked and typed. A script returns plain Luau tables; they cross to
//! the interface as JSON and are read here, so that a mistake is reported to the author in
//! words that name the field, and the interface only ever sees values that make sense.

use std::ops::Range;

use serde_json::Value;

use super::kind::ProviderKind;
use crate::host::TextEdit;
use crate::snapshot::Position;
use crate::system::FileEdits;

/// The most items, edits or other entries one answer may hold; the rest is dropped.
pub const MAX_ENTRIES: usize = 5_000;

/// The longest text kept of a label, a title or a detail, in characters.
const MAX_LABEL_CHARS: usize = 200;

/// The longest text kept of documentation, a hover or a suggestion, in bytes.
const MAX_TEXT_BYTES: usize = 64 * 1024;

/// A stretch of the document between two places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    /// Where it starts.
    pub from: Position,
    /// Where it ends; the same as `from` for a point.
    pub to: Position,
}

/// What a completion item is, which decides its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// A function, method or constructor.
    Function,
    /// A class, struct, enum, interface or other type.
    Type,
    /// A module or namespace.
    Module,
    /// A field or property.
    Property,
    /// A variable or parameter.
    Variable,
    /// A constant or an enum member.
    Constant,
    /// A keyword.
    Keyword,
    /// A snippet.
    Snippet,
    /// Anything else.
    Other,
}

impl ItemKind {
    const NAMES: &'static str = "\"function\", \"method\", \"constructor\", \"class\", \"struct\", \
        \"enum\", \"interface\", \"type\", \"module\", \"namespace\", \"field\", \"property\", \
        \"variable\", \"constant\", \"enum_member\", \"keyword\", \"snippet\" or \"text\"";

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "function" | "method" | "constructor" => Self::Function,
            "class" | "struct" | "enum" | "interface" | "type" => Self::Type,
            "module" | "namespace" => Self::Module,
            "field" | "property" => Self::Property,
            "variable" => Self::Variable,
            "constant" | "enum_member" | "value" => Self::Constant,
            "keyword" => Self::Keyword,
            "snippet" => Self::Snippet,
            "text" | "other" => Self::Other,
            _ => return None,
        })
    }
}

/// One entry of a completion list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// What the list shows and, without `insert`, what is written.
    pub label: String,
    /// What it is.
    pub kind: ItemKind,
    /// A short note after the label, such as a type.
    pub detail: Option<String>,
    /// Longer text for the panel beside the list, Markdown.
    pub docs: Option<String>,
    /// What is written; the label when unset.
    pub insert: Option<String>,
    /// Whether `insert` is a snippet with placeholders such as `${1:name}`.
    pub snippet: bool,
    /// What the item replaces; the word before the cursor when unset.
    pub replace: Option<Span>,
    /// Edits elsewhere in the document made along with it, such as an import.
    pub edits: Vec<TextEdit>,
    /// What the list is ordered by; the label when unset.
    pub sort: Option<String>,
    /// What typing is matched against; the label when unset.
    pub filter: Option<String>,
    /// Whether the item is the one selected first.
    pub preselect: bool,
}

/// What a completion provider answered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CompletionList {
    /// The items.
    pub items: Vec<CompletionItem>,
    /// Whether the list is only some of what fits what was typed, so that typing more should
    /// ask again.
    pub incomplete: bool,
}

/// A place a definition or a reference is at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    /// The file; the document asked about when unset.
    pub path: Option<String>,
    /// Where in it.
    pub span: Span,
}

/// What a symbol is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolKind {
    /// A file.
    File,
    /// A module.
    Module,
    /// A namespace.
    Namespace,
    /// A package.
    Package,
    /// A class.
    Class,
    /// A method.
    Method,
    /// A property.
    Property,
    /// A field.
    Field,
    /// A constructor.
    Constructor,
    /// An enum.
    Enum,
    /// An interface.
    Interface,
    /// A function.
    Function,
    /// A variable.
    Variable,
    /// A constant.
    Constant,
    /// A string.
    String,
    /// A number.
    Number,
    /// A boolean.
    Boolean,
    /// An array.
    Array,
    /// An object.
    Object,
    /// A key.
    Key,
    /// A null.
    Null,
    /// A member of an enum.
    EnumMember,
    /// A struct.
    Struct,
    /// An event.
    Event,
    /// An operator.
    Operator,
    /// A type parameter.
    TypeParameter,
}

impl SymbolKind {
    const NAMES: &'static str = "\"file\", \"module\", \"namespace\", \"package\", \"class\", \
        \"method\", \"property\", \"field\", \"constructor\", \"enum\", \"interface\", \
        \"function\", \"variable\", \"constant\", \"string\", \"number\", \"boolean\", \"array\", \
        \"object\", \"key\", \"null\", \"enum_member\", \"struct\", \"event\", \"operator\" or \
        \"type_parameter\"";

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "file" => Self::File,
            "module" => Self::Module,
            "namespace" => Self::Namespace,
            "package" => Self::Package,
            "class" => Self::Class,
            "method" => Self::Method,
            "property" => Self::Property,
            "field" => Self::Field,
            "constructor" => Self::Constructor,
            "enum" => Self::Enum,
            "interface" => Self::Interface,
            "function" => Self::Function,
            "variable" => Self::Variable,
            "constant" => Self::Constant,
            "string" => Self::String,
            "number" => Self::Number,
            "boolean" => Self::Boolean,
            "array" => Self::Array,
            "object" => Self::Object,
            "key" => Self::Key,
            "null" => Self::Null,
            "enum_member" => Self::EnumMember,
            "struct" => Self::Struct,
            "event" => Self::Event,
            "operator" => Self::Operator,
            "type_parameter" => Self::TypeParameter,
            _ => return None,
        })
    }
}

/// A symbol of a document, listed flat in the order it appears, with the name of the one it
/// sits in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentSymbol {
    /// Its name.
    pub name: String,
    /// What it is.
    pub kind: SymbolKind,
    /// The name of the symbol that holds it.
    pub container: Option<String>,
    /// Where its name is, which going to it lands on.
    pub name_span: Span,
    /// Everything it spans, its body included.
    pub scope: Span,
}

/// A change or a command offered for the cursor or the selection.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeAction {
    /// What it says in the list.
    pub title: String,
    /// `quickfix`, `refactor` or `source`, or something under one of them such as
    /// `refactor.extract`.
    pub kind: String,
    /// Edits to the document, made together as one step.
    pub edits: Vec<TextEdit>,
    /// Edits to other files, each in the positions of the file as it is on disk. They need
    /// the `files:write` permission and are shown to the person before they are made.
    pub files: Vec<FileEdits>,
    /// A command of the extension to run after the edits.
    pub command: Option<String>,
    /// What the command gets as `ctx.args`.
    pub args: Option<Value>,
    /// Whether it is the fix to prefer when several fix the same thing.
    pub preferred: bool,
}

/// How an inlay hint reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKind {
    /// The type of the code before it.
    Type,
    /// The name of the parameter the argument after it is passed to.
    Parameter,
    /// Anything else.
    Other,
}

/// Text shown inside the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// Where it is shown.
    pub at: Position,
    /// What it says.
    pub label: String,
    /// What it is about.
    pub kind: HintKind,
    /// Whether a space separates it from the text before.
    pub pad_left: bool,
    /// Whether a space separates it from the text after.
    pub pad_right: bool,
}

/// A clickable text after a declaration.
#[derive(Debug, Clone, PartialEq)]
pub struct Lens {
    /// The line it belongs to, from 0.
    pub line: u32,
    /// What it says.
    pub title: String,
    /// The command of the extension a click runs.
    pub command: Option<String>,
    /// What the command gets as `ctx.args`.
    pub args: Option<Value>,
}

/// The call around the cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    /// The whole signature, as one line.
    pub label: String,
    /// The bytes of `label` that are the parameter being typed.
    pub active: Option<Range<usize>>,
}

/// A stretch of lines that can be folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fold {
    /// First line, from 0; it stays visible.
    pub start: u32,
    /// Last line, from 0.
    pub end: u32,
}

/// How serious a diagnostic is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    /// Something that is wrong.
    Error,
    /// Something that is likely wrong.
    Warning,
    /// A remark.
    Info,
    /// A suggestion.
    Hint,
}

/// A change that puts a diagnostic right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticFix {
    /// What the change does.
    pub title: String,
    /// The edits, made together as one step.
    pub edits: Vec<TextEdit>,
}

/// A problem an extension reports for a range of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionDiagnostic {
    /// What is underlined.
    pub span: Span,
    /// How serious it is.
    pub severity: DiagnosticSeverity,
    /// What is wrong.
    pub message: String,
    /// Names the check that found it; the collection's name when unset.
    pub source: Option<String>,
    /// The check's own code for it.
    pub code: Option<String>,
    /// Changes that put it right.
    pub fixes: Vec<DiagnosticFix>,
}

/// An answer of a provider, as the interface reads it.
#[derive(Debug, Clone, PartialEq)]
pub enum Provided {
    /// Items for the completion menu.
    Completion(CompletionList),
    /// Markdown for the hover popup; empty when there is nothing to say.
    Hover(String),
    /// Where a symbol is defined or used.
    Locations(Vec<Location>),
    /// The symbols of a document.
    Symbols(Vec<DocumentSymbol>),
    /// Code actions.
    Actions(Vec<CodeAction>),
    /// Edits to the document.
    Edits(Vec<TextEdit>),
    /// The whole document as it should be; the interface works out the edits.
    Text(String),
    /// Inlay hints.
    Hints(Vec<Hint>),
    /// Code lenses.
    Lenses(Vec<Lens>),
    /// The signature of a call.
    Signature(Option<Signature>),
    /// Text to show after the cursor.
    Inline(Option<String>),
    /// Foldable lines.
    Folds(Vec<Fold>),
}

impl Provided {
    /// Reads what a provider of `kind` returned. `Null` is nothing to offer.
    ///
    /// # Errors
    ///
    /// A sentence that names what is wrong, for the author of the extension.
    pub fn parse(kind: ProviderKind, value: &Value) -> Result<Self, String> {
        match kind {
            ProviderKind::Completion => completion(value).map(Self::Completion),
            ProviderKind::Hover => hover(value).map(Self::Hover),
            ProviderKind::Definition | ProviderKind::References => {
                locations(value).map(Self::Locations)
            }
            ProviderKind::Symbols => symbols(value).map(Self::Symbols),
            ProviderKind::CodeActions => actions(value).map(Self::Actions),
            ProviderKind::Format | ProviderKind::FormatRange => match value {
                Value::String(text) => Ok(Self::Text(clip(text, usize::MAX))),
                _ => edits(value, "an edit").map(Self::Edits),
            },
            ProviderKind::InlayHints => hints(value).map(Self::Hints),
            ProviderKind::CodeLens => lenses(value).map(Self::Lenses),
            ProviderKind::SignatureHelp => signature(value).map(Self::Signature),
            ProviderKind::InlineCompletion => inline(value).map(Self::Inline),
            ProviderKind::Folding => folds(value).map(Self::Folds),
        }
    }
}

/// The entries of an answer that is a list, or a single entry standing for a list of one.
fn entries<'a>(value: &'a Value, what: &str) -> Result<&'a [Value], String> {
    match value {
        Value::Null => Ok(&[]),
        Value::Array(list) => Ok(&list[..list.len().min(MAX_ENTRIES)]),
        Value::Object(_) => Ok(std::slice::from_ref(value)),
        _ => Err(format!("expected a list of {what}")),
    }
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| format!("{what} must be a table"))
}

fn text(
    item: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<Option<String>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("{what}: `{key}` must be text")),
    }
}

fn required(
    item: &serde_json::Map<String, Value>,
    key: &str,
    what: &str,
) -> Result<String, String> {
    text(item, key, what)?
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| format!("{what} needs a non-empty `{key}`"))
}

fn flag(item: &serde_json::Map<String, Value>, key: &str, what: &str) -> Result<bool, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(format!("{what}: `{key}` must be true or false")),
    }
}

/// `text` cut to at most `max` bytes at a character boundary.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

fn short(text: &str) -> String {
    let mut label: String = text.chars().take(MAX_LABEL_CHARS).collect();
    label = label.replace(['\r', '\n'], " ");
    label
}

/// A number counted from 1 as the zero-based part of a place.
fn part(value: Option<&Value>, key: &str, what: &str) -> Result<u32, String> {
    let number = value
        .and_then(Value::as_f64)
        .filter(|number| number.fract() == 0.0 && *number >= 1.0 && *number <= f64::from(u32::MAX))
        .ok_or_else(|| format!("{what}: `{key}` must be a whole number from 1"))?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the number is a whole number within the range of u32, checked above"
    )]
    let whole = number as u32;
    Ok(whole - 1)
}

/// `{ line = 3, col = 5 }` as a position.
fn position(value: Option<&Value>, what: &str) -> Result<Position, String> {
    let item = value
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{what} must be a place such as {{ line = 1, col = 1 }}"))?;
    Ok(Position::new(
        part(item.get("line"), "line", what)?,
        part(item.get("col"), "col", what)?,
    ))
}

/// The `from` and `to` of `item`; `to` is `from` when it is left out.
fn span(item: &serde_json::Map<String, Value>, what: &str) -> Result<Span, String> {
    let from = position(item.get("from"), &format!("{what}: `from`"))?;
    let to = match item.get("to") {
        None | Some(Value::Null) => from,
        other => position(other, &format!("{what}: `to`"))?,
    };
    if to < from {
        return Err(format!("{what}: `to` comes before `from`"));
    }
    Ok(Span { from, to })
}

fn edits(value: &Value, what: &str) -> Result<Vec<TextEdit>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "edits")?.iter().enumerate() {
        let label = format!("{what} {}", index + 1);
        let item = object(item, &label)?;
        let range = span(item, &label)?;
        found.push(TextEdit {
            start: range.from,
            end: range.to,
            text: text(item, "text", &label)?.unwrap_or_default(),
        });
    }
    found.sort_by_key(|edit| (edit.start, edit.end));
    if found.windows(2).any(|pair| pair[1].start < pair[0].end) {
        return Err("edits must not overlap".to_owned());
    }
    Ok(found)
}

fn completion(value: &Value) -> Result<CompletionList, String> {
    let (list, incomplete) = match value {
        Value::Object(map) if map.contains_key("items") => (
            map.get("items").unwrap_or(&Value::Null),
            flag(map, "incomplete", "the completion list")?,
        ),
        other => (other, false),
    };
    let mut items = Vec::new();
    for (index, item) in entries(list, "completion items")?.iter().enumerate() {
        let what = format!("completion item {}", index + 1);
        items.push(completion_item(item, &what)?);
    }
    Ok(CompletionList { items, incomplete })
}

fn completion_item(value: &Value, what: &str) -> Result<CompletionItem, String> {
    // A bare string is an item that is only its label.
    if let Value::String(label) = value {
        return Ok(CompletionItem {
            label: short(label),
            kind: ItemKind::Other,
            detail: None,
            docs: None,
            insert: None,
            snippet: false,
            replace: None,
            edits: Vec::new(),
            sort: None,
            filter: None,
            preselect: false,
        });
    }
    let item = object(value, what)?;
    let kind = match text(item, "kind", what)? {
        None => ItemKind::Other,
        Some(name) => ItemKind::parse(&name).ok_or_else(|| {
            format!(
                "{what}: unknown kind `{name}`; expected {}",
                ItemKind::NAMES
            )
        })?,
    };
    let replace = match item.get("replace") {
        None | Some(Value::Null) => None,
        Some(Value::Object(range)) => Some(span(range, &format!("{what}: `replace`"))?),
        Some(_) => return Err(format!("{what}: `replace` must be a range")),
    };
    Ok(CompletionItem {
        label: short(&required(item, "label", what)?),
        kind,
        detail: text(item, "detail", what)?.map(|detail| short(&detail)),
        docs: text(item, "docs", what)?.map(|docs| clip(&docs, MAX_TEXT_BYTES)),
        insert: text(item, "insert", what)?.map(|insert| clip(&insert, MAX_TEXT_BYTES)),
        snippet: flag(item, "snippet", what)?,
        replace,
        edits: match item.get("edits") {
            None | Some(Value::Null) => Vec::new(),
            Some(list) => edits(list, &format!("{what}: an edit"))?,
        },
        sort: text(item, "sort", what)?,
        filter: text(item, "filter", what)?,
        preselect: flag(item, "preselect", what)?,
    })
}

fn hover(value: &Value) -> Result<String, String> {
    let parts: Vec<String> = match value {
        Value::Null => Vec::new(),
        Value::String(text) => vec![text.clone()],
        Value::Array(list) => list
            .iter()
            .map(|item| match item {
                Value::String(text) => Ok(text.clone()),
                _ => Err("a hover is Markdown text, or a list of it".to_owned()),
            })
            .collect::<Result<_, _>>()?,
        Value::Object(map) => text(map, "contents", "the hover")?.into_iter().collect(),
        _ => return Err("a hover is Markdown text, or a list of it".to_owned()),
    };
    let joined = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    Ok(clip(&joined, MAX_TEXT_BYTES))
}

fn locations(value: &Value) -> Result<Vec<Location>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "locations")?.iter().enumerate() {
        let what = format!("location {}", index + 1);
        let item = object(item, &what)?;
        found.push(Location {
            path: text(item, "path", &what)?,
            span: span(item, &what)?,
        });
    }
    Ok(found)
}

fn symbols(value: &Value) -> Result<Vec<DocumentSymbol>, String> {
    let mut found = Vec::new();
    for item in entries(value, "symbols")? {
        push_symbol(item, None, 0, &mut found)?;
        if found.len() >= MAX_ENTRIES {
            break;
        }
    }
    found.sort_by_key(|symbol| symbol.scope.from);
    Ok(found)
}

/// The deepest nesting of symbols that is followed.
const MAX_SYMBOL_DEPTH: usize = 16;

fn push_symbol(
    value: &Value,
    container: Option<&str>,
    depth: usize,
    out: &mut Vec<DocumentSymbol>,
) -> Result<(), String> {
    let what = format!("symbol {}", out.len() + 1);
    let item = object(value, &what)?;
    let name = required(item, "name", &what)?;
    let kind = match text(item, "kind", &what)? {
        None => SymbolKind::Variable,
        Some(kind) => SymbolKind::parse(&kind).ok_or_else(|| {
            format!(
                "{what}: unknown kind `{kind}`; expected {}",
                SymbolKind::NAMES
            )
        })?,
    };
    let scope = span(item, &what)?;
    let name_span = match item.get("name_range") {
        None | Some(Value::Null) => Span {
            from: scope.from,
            to: scope.from,
        },
        Some(Value::Object(range)) => span(range, &format!("{what}: `name_range`"))?,
        Some(_) => return Err(format!("{what}: `name_range` must be a range")),
    };
    // Every child keeps a copy of its container's name, so it is the clipped one that they get.
    let shown = short(&name);
    out.push(DocumentSymbol {
        name: shown.clone(),
        kind,
        container: container.map(str::to_owned),
        name_span,
        scope,
    });
    if depth < MAX_SYMBOL_DEPTH
        && let Some(Value::Array(children)) = item.get("children")
    {
        for child in children {
            if out.len() >= MAX_ENTRIES {
                break;
            }
            push_symbol(child, Some(&shown), depth + 1, out)?;
        }
    }
    Ok(())
}

fn actions(value: &Value) -> Result<Vec<CodeAction>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "code actions")?.iter().enumerate() {
        let what = format!("code action {}", index + 1);
        let item = object(item, &what)?;
        let edits = match item.get("edits") {
            None | Some(Value::Null) => Vec::new(),
            Some(list) => edits(list, &format!("{what}: an edit"))?,
        };
        let files = match item.get("files") {
            None | Some(Value::Null) => Vec::new(),
            Some(list) => action_files(list, &what)?,
        };
        let command = text(item, "command", &what)?;
        if edits.is_empty() && files.is_empty() && command.is_none() {
            return Err(format!("{what} needs `edits`, `files` or a `command`"));
        }
        found.push(CodeAction {
            title: short(&required(item, "title", &what)?),
            kind: text(item, "kind", &what)?.unwrap_or_else(|| "quickfix".to_owned()),
            edits,
            files,
            command,
            args: item.get("args").filter(|args| !args.is_null()).cloned(),
            preferred: flag(item, "preferred", &what)?,
        });
    }
    Ok(found)
}

/// The `files` of a code action: `{ path = "...", edits = { ... } }` for each.
fn action_files(value: &Value, what: &str) -> Result<Vec<FileEdits>, String> {
    let mut found = Vec::new();
    for (index, file) in entries(value, "files")?.iter().enumerate() {
        let label = format!("{what}: file {}", index + 1);
        let file = object(file, &label)?;
        found.push(FileEdits {
            path: required(file, "path", &label)?,
            edits: edits(
                file.get("edits").unwrap_or(&Value::Null),
                &format!("{label}: an edit"),
            )?,
        });
    }
    Ok(found)
}

fn hints(value: &Value) -> Result<Vec<Hint>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "hints")?.iter().enumerate() {
        let what = format!("hint {}", index + 1);
        let item = object(item, &what)?;
        let kind = match text(item, "kind", &what)?.as_deref() {
            None | Some("other") => HintKind::Other,
            Some("type") => HintKind::Type,
            Some("parameter") => HintKind::Parameter,
            Some(other) => {
                return Err(format!(
                    "{what}: unknown kind `{other}`; expected \"type\", \"parameter\" or \"other\""
                ));
            }
        };
        found.push(Hint {
            at: position(item.get("at"), &format!("{what}: `at`"))?,
            label: short(&required(item, "label", &what)?),
            kind,
            pad_left: flag(item, "pad_left", &what)?,
            pad_right: flag(item, "pad_right", &what)?,
        });
    }
    Ok(found)
}

fn lenses(value: &Value) -> Result<Vec<Lens>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "lenses")?.iter().enumerate() {
        let what = format!("lens {}", index + 1);
        let item = object(item, &what)?;
        found.push(Lens {
            line: part(item.get("line"), "line", &what)?,
            title: short(&required(item, "title", &what)?),
            command: text(item, "command", &what)?,
            args: item.get("args").filter(|args| !args.is_null()).cloned(),
        });
    }
    found.sort_by_key(|lens| lens.line);
    Ok(found)
}

fn signature(value: &Value) -> Result<Option<Signature>, String> {
    let item = match value {
        Value::Null => return Ok(None),
        Value::String(label) => {
            return Ok(Some(Signature {
                label: short(label),
                active: None,
            }));
        }
        other => object(other, "a signature")?,
    };
    let label = short(&required(item, "label", "a signature")?);
    let parameters: Vec<String> = match item.get("parameters") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list
            .iter()
            .map(|parameter| match parameter {
                Value::String(name) => Ok(name.clone()),
                Value::Object(map) => required(map, "label", "a parameter"),
                _ => Err("a parameter is text or a table with a `label`".to_owned()),
            })
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("a signature's `parameters` must be a list".to_owned()),
    };
    // Counted from 1, like everything the script sees.
    let active = match item.get("active") {
        None | Some(Value::Null) => None,
        Some(number) => Some(part(Some(number), "active", "a signature")? as usize),
    };
    let range = active
        .and_then(|index| parameters.get(index))
        .and_then(|name| {
            // Searched after the opening parenthesis, so a parameter named like the function is
            // not found in its name.
            let from = label.find('(').unwrap_or(0);
            label[from..]
                .find(name.as_str())
                .map(|at| from + at..from + at + name.len())
        });
    Ok(Some(Signature {
        label,
        active: range,
    }))
}

fn inline(value: &Value) -> Result<Option<String>, String> {
    let suggestion = match value {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        Value::Object(map) => text(map, "text", "the suggestion")?,
        _ => return Err("a suggestion is text, or a table with `text`".to_owned()),
    };
    Ok(suggestion
        .map(|suggestion| clip(&suggestion, MAX_TEXT_BYTES))
        .filter(|suggestion| !suggestion.is_empty()))
}

/// Reads the list a script gives `set` of a diagnostics collection.
///
/// # Errors
///
/// A sentence that names the entry and the field that is wrong.
pub fn parse_diagnostics(value: &Value) -> Result<Vec<ExtensionDiagnostic>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "diagnostics")?.iter().enumerate() {
        let what = format!("diagnostic {}", index + 1);
        let item = object(item, &what)?;
        let severity = match text(item, "severity", &what)?.as_deref() {
            None | Some("error") => DiagnosticSeverity::Error,
            Some("warning") => DiagnosticSeverity::Warning,
            Some("info") => DiagnosticSeverity::Info,
            Some("hint") => DiagnosticSeverity::Hint,
            Some(other) => {
                return Err(format!(
                    "{what}: unknown severity `{other}`; expected \"error\", \"warning\", \
                     \"info\" or \"hint\""
                ));
            }
        };
        let mut fixes = Vec::new();
        if let Some(list) = item.get("fixes").filter(|list| !list.is_null()) {
            for (number, fix) in entries(list, "fixes")?.iter().enumerate() {
                let label = format!("{what}: fix {}", number + 1);
                let fix = object(fix, &label)?;
                fixes.push(DiagnosticFix {
                    title: short(&required(fix, "title", &label)?),
                    edits: edits(
                        fix.get("edits").unwrap_or(&Value::Null),
                        &format!("{label}: an edit"),
                    )?,
                });
            }
        }
        found.push(ExtensionDiagnostic {
            span: span(item, &what)?,
            severity,
            message: clip(&required(item, "message", &what)?, MAX_TEXT_BYTES),
            source: text(item, "source", &what)?,
            code: text(item, "code", &what)?,
            fixes,
        });
    }
    Ok(found)
}

fn folds(value: &Value) -> Result<Vec<Fold>, String> {
    let mut found = Vec::new();
    for (index, item) in entries(value, "folds")?.iter().enumerate() {
        let what = format!("fold {}", index + 1);
        let item = object(item, &what)?;
        let (start, end) = (
            part(item.get("from"), "from", &what)?,
            part(item.get("to"), "to", &what)?,
        );
        if end > start {
            found.push(Fold { start, end });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn parse(kind: ProviderKind, value: &Value) -> Result<Provided, String> {
        Provided::parse(kind, value)
    }

    #[test]
    fn completion_items_are_read_with_their_places_from_1() {
        let answer = json!({
            "incomplete": true,
            "items": [
                "plain",
                {
                    "label": "build", "kind": "method", "detail": "()", "docs": "Builds.",
                    "insert": "build(${1:target})$0", "snippet": true,
                    "replace": { "from": { "line": 2, "col": 3 }, "to": { "line": 2, "col": 5 } },
                    "edits": [{ "from": { "line": 1, "col": 1 }, "text": "use x\n" }],
                    "sort": "a", "filter": "bld", "preselect": true
                }
            ]
        });
        let Provided::Completion(list) = parse(ProviderKind::Completion, &answer).unwrap() else {
            panic!("not a completion list");
        };
        assert!(list.incomplete);
        assert_eq!(list.items[0].label, "plain");
        let item = &list.items[1];
        assert_eq!(item.kind, ItemKind::Function);
        assert!(item.snippet && item.preselect);
        assert_eq!(item.replace.unwrap().from, Position::new(1, 2));
        assert_eq!(item.edits[0].start, Position::new(0, 0));
        assert_eq!(item.filter.as_deref(), Some("bld"));
    }

    #[test]
    fn a_list_without_the_table_is_the_items() {
        let answer = json!([{ "label": "a" }, { "label": "b" }]);
        let Provided::Completion(list) = parse(ProviderKind::Completion, &answer).unwrap() else {
            panic!("not a completion list");
        };
        assert_eq!(list.items.len(), 2);
        assert!(!list.incomplete);
    }

    #[test]
    fn a_mistake_names_the_item_and_the_field() {
        let error = parse(
            ProviderKind::Completion,
            &json!([{ "label": "a" }, { "kind": "x" }]),
        )
        .unwrap_err();
        assert!(error.contains("completion item 2"), "{error}");
        assert!(error.contains("unknown kind `x`"), "{error}");
        let error = parse(ProviderKind::Completion, &json!([{ "label": 3 }])).unwrap_err();
        assert!(error.contains("`label` must be text"), "{error}");
        let error = parse(ProviderKind::Hover, &json!({ "contents": 3 })).unwrap_err();
        assert!(error.contains("`contents` must be text"), "{error}");
    }

    #[test]
    fn nothing_is_no_items() {
        for kind in ProviderKind::ALL {
            assert!(parse(kind, &Value::Null).is_ok(), "{kind:?}");
        }
    }

    #[test]
    fn a_hover_joins_its_parts() {
        let joined = parse(ProviderKind::Hover, &json!(["one", " ", "two"])).unwrap();
        assert_eq!(joined, Provided::Hover("one\n\ntwo".to_owned()));
    }

    #[test]
    fn edits_are_ordered_and_must_not_overlap() {
        let at = |line: u32, col: u32| json!({ "line": line, "col": col });
        let ok = json!([
            { "from": at(2, 1), "to": at(2, 3), "text": "b" },
            { "from": at(1, 1), "to": at(1, 2), "text": "a" },
        ]);
        let Provided::Edits(found) = parse(ProviderKind::Format, &ok).unwrap() else {
            panic!("not edits");
        };
        assert_eq!(found[0].text, "a");
        let overlapping = json!([
            { "from": at(1, 1), "to": at(1, 5), "text": "a" },
            { "from": at(1, 3), "to": at(1, 6), "text": "b" },
        ]);
        let error = parse(ProviderKind::Format, &overlapping).unwrap_err();
        assert!(error.contains("overlap"), "{error}");
    }

    #[test]
    fn a_formatter_may_answer_with_the_whole_text() {
        let answer = parse(ProviderKind::Format, &json!("a = 1\n")).unwrap();
        assert_eq!(answer, Provided::Text("a = 1\n".to_owned()));
    }

    #[test]
    fn a_place_below_1_is_refused() {
        let error = parse(
            ProviderKind::Definition,
            &json!([{ "from": { "line": 0, "col": 1 } }]),
        )
        .unwrap_err();
        assert!(
            error.contains("location 1") && error.contains("from 1"),
            "{error}"
        );
    }

    #[test]
    fn a_long_container_name_is_clipped_in_its_children() {
        let at = |line: u32| json!({ "line": line, "col": 1 });
        let long = "n".repeat(MAX_LABEL_CHARS * 4);
        let answer = json!([{
            "name": long, "kind": "class", "from": at(1), "to": at(9),
            "children": [{ "name": "a", "kind": "method", "from": at(2), "to": at(3) }]
        }]);
        let Provided::Symbols(found) = parse(ProviderKind::Symbols, &answer).unwrap() else {
            panic!("not symbols");
        };
        let container = found[1].container.as_deref().unwrap();
        assert_eq!(container.chars().count(), MAX_LABEL_CHARS);
        assert_eq!(container, found[0].name);
    }

    #[test]
    fn symbols_are_flattened_with_their_containers() {
        let at = |line: u32| json!({ "line": line, "col": 1 });
        let answer = json!([{
            "name": "outer", "kind": "class", "from": at(1), "to": at(9),
            "children": [{ "name": "inner", "kind": "method", "from": at(2), "to": at(4) }]
        }]);
        let Provided::Symbols(found) = parse(ProviderKind::Symbols, &answer).unwrap() else {
            panic!("not symbols");
        };
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].container.as_deref(), Some("outer"));
        assert_eq!(found[1].scope.from.line, 1);
    }

    #[test]
    fn a_code_action_needs_edits_or_a_command() {
        let error = parse(ProviderKind::CodeActions, &json!([{ "title": "Fix" }])).unwrap_err();
        assert!(error.contains("`edits`, `files` or a `command`"), "{error}");
        let Provided::Actions(found) = parse(
            ProviderKind::CodeActions,
            &json!([{ "title": "Run", "command": "x.run", "args": { "n": 1 } }]),
        )
        .unwrap() else {
            panic!("not actions");
        };
        assert_eq!(found[0].kind, "quickfix");
        assert_eq!(found[0].args, Some(json!({ "n": 1 })));
    }

    #[test]
    fn a_code_action_may_change_other_files() {
        let at = json!({ "line": 2, "col": 1 });
        let answer = json!([{
            "title": "Move it",
            "files": [{ "path": "src/lib.rs", "edits": [{ "from": at, "text": "x" }] }],
        }]);
        let Provided::Actions(found) = parse(ProviderKind::CodeActions, &answer).unwrap() else {
            panic!("not actions");
        };
        assert_eq!(found[0].files[0].path, "src/lib.rs");
        assert_eq!(found[0].files[0].edits[0].start, Position::new(1, 0));
        let broken = json!([{ "title": "t", "files": [{ "edits": [] }] }]);
        let error = parse(ProviderKind::CodeActions, &broken).unwrap_err();
        assert!(
            error.contains("code action 1: file 1") && error.contains("`path`"),
            "{error}"
        );
    }

    #[test]
    fn the_active_parameter_is_found_after_the_parenthesis() {
        let answer = json!({
            "label": "area(area: number, scale: number)",
            "parameters": ["area: number", "scale: number"],
            "active": 2
        });
        let Provided::Signature(Some(signature)) =
            parse(ProviderKind::SignatureHelp, &answer).unwrap()
        else {
            panic!("no signature");
        };
        let range = signature.active.unwrap();
        assert_eq!(&signature.label[range], "scale: number");
    }

    #[test]
    fn a_suggestion_is_text_or_a_table_and_never_empty() {
        assert_eq!(
            parse(ProviderKind::InlineCompletion, &json!("rest")).unwrap(),
            Provided::Inline(Some("rest".to_owned()))
        );
        assert_eq!(
            parse(ProviderKind::InlineCompletion, &json!({ "text": "" })).unwrap(),
            Provided::Inline(None)
        );
    }

    #[test]
    fn folds_need_more_than_one_line() {
        let answer = json!([
            { "from": 3, "to": 3 },
            { "from": 5, "to": 9 },
        ]);
        let Provided::Folds(found) = parse(ProviderKind::Folding, &answer).unwrap() else {
            panic!("not folds");
        };
        assert_eq!(found, [Fold { start: 4, end: 8 }]);
    }

    #[test]
    fn text_is_cut_on_a_character_boundary() {
        assert_eq!(clip("aé", 2), "a");
        assert_eq!(clip("abc", 10), "abc");
    }

    #[test]
    fn long_lists_are_cut() {
        let items: Vec<Value> = (0..MAX_ENTRIES + 10)
            .map(|number| json!({ "label": number.to_string() }))
            .collect();
        let Provided::Completion(list) =
            parse(ProviderKind::Completion, &Value::Array(items)).unwrap()
        else {
            panic!("not a completion list");
        };
        assert_eq!(list.items.len(), MAX_ENTRIES);
    }
}
