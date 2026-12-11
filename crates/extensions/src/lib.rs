//! Extension manifests and the Luau host.
//!
//! An extension is a folder with an `extension.toml` and, optionally, a Luau
//! script. [`load_dir`] reads manifests; [`Host`] runs scripts, each in its
//! own sandboxed VM on its own thread.

#![warn(missing_docs)]

mod api;
mod automation;
mod build_grammar;
mod builtin;
mod builtin_extensions;
mod check;
mod claims;
pub mod cli;
mod contributions;
mod debuggers;
mod decoration;
mod error;
mod extension;
mod hints;
mod host;
mod language;
mod languages;
mod manifest;
mod package;
mod preferences;
mod profile;
mod scaffold;
mod scaffold_language;
mod schema;
mod site;
mod snapshot;
mod storage;
mod system;
mod types;
mod ui;
mod worker;

pub use automation::{PROBLEM_MATCHERS, TaskContribution, TaskGroup, TestProviderContribution};
pub use builtin::{BUILTIN_COMMANDS, BuiltinCommand, builtin_command};
pub use builtin_extensions::{
    BUILTIN_EXTENSIONS, BuiltinExtension, SwitchedOff, builtin_extension, builtin_of_language,
};
pub use check::{Finding, README_FILE, Report, Severity, check};
pub use claims::{Refused, owner_of_id, settle_claims};
pub use contributions::{
    API_VERSION, Condition, KeybindingContribution, MenuContribution, MenuPlace, Permission,
    SettingContribution, SettingKind, StatusItemContribution, When,
};
pub use debuggers::{
    AdapterLaunch, AttributeKind, AttributeRequest, DebugEvent, DebuggerAttribute,
    DebuggerConfiguration, DebuggerConnection, DebuggerContribution, DebuggerVariant,
    RESERVED_TYPES, StopLocation,
};
pub use decoration::{Decoration, DecorationKind, Piece, RowsSide, Tone};
pub use error::ExtensionError;
pub use extension::{Extension, load_dir};
pub use host::{
    CommandContext, DocumentChange, Event, Host, Level, Limits, MAX_TEXT_BYTES, PickItem, Request,
    TextEdit, Token, WebSource,
};
pub use language::{GrammarContribution, LanguageContribution, QueriesContribution};
pub use languages::{
    Cancel, CancelOnDrop, CodeAction, CompletionItem, CompletionList, DiagnosticFix,
    DiagnosticSeverity, Document, DocumentSymbol, ExtensionDiagnostic, Fold, Hint, HintKind,
    ItemKind, Lens, Location, Provided, ProviderInfo, ProviderKind, ProviderRequest, Provision,
    Query, Selector, Signature, Snippet, SnippetSet, Span, SymbolKind, parse_snippets,
};
pub use manifest::{
    Activation, CommandContribution, EditorContribution, MANIFEST_FILE, Manifest, PageContribution,
    ServerContribution, SnippetContribution, ThemeContribution, ToolContribution, ViewContribution,
    ViewLocation,
};
pub use package::{
    PACKAGE_EXTENSION, PackageError, Prepared, is_package, pack, package_name, prepare,
    shipped_files, uninstall,
};
pub use preferences::{PREFERENCES_FILE, Preferences};
pub use profile::{Activity, FunctionCost, HISTORY_SECONDS, Holdings, Profile, RecentError};
pub use scaffold::{ScaffoldError, Scaffolded, Template, id_for, scaffold};
pub use schema::{SCHEMA_FILE, json_schema};
pub use site::{ScriptSite, script_site};
pub use snapshot::{DocumentSnapshot, EditorSnapshot, Folder, Position, Selection};
pub use system::{
    FileEdits, FileMark, TerminalEvent, TerminalSpec, TestItem, TestJob, TestOutcome, TestRequest,
    TestRunRequest, TestStatus,
};
pub use types::{API_TYPES, TYPES_FILE};
pub use ui::{
    Action, Align, Badge, Button, ButtonKind, Cell, Chart, ChartKind, Children, Code, Column,
    Columns, Divider, Empty, Field, Form, HandlerId, Height, Image, ImageSource, Input, Kbd, Link,
    List, MAX_DEPTH, MAX_NODES, Markdown, MenuEntry, Node, Num, Progress, Row, Section, Select,
    SelectOption, Series, Sort, Span as InlineSpan, Split, SplitSize, Stack, Stat, TabItem, Table,
    TableRow, Tabs, Text, TextSpan, Toggle, ToolAction, ViewEvent, ViewState, ViewTool, ViewTree,
    ViewUpdate, ViewValue, count_nodes,
};
