//! Extension manifests and the Luau host.
//!
//! An extension is a folder with an `extension.toml` and, optionally, a Luau
//! script. [`load_dir`] reads manifests; [`Host`] runs scripts, each in its
//! own sandboxed VM on its own thread.

#![warn(missing_docs)]

mod api;
mod error;
mod extension;
mod host;
mod manifest;
mod ui;
mod worker;

pub use error::ExtensionError;
pub use extension::{Extension, load_dir};
pub use host::{CommandContext, Event, Host, Level, Limits, MAX_TEXT_BYTES, Request};
pub use manifest::{
    Activation, CommandContribution, LanguageContribution, MANIFEST_FILE, Manifest,
    ServerContribution, ThemeContribution, ViewContribution, ViewLocation,
};
pub use ui::{
    Action, Button, ButtonKind, Children, Divider, Empty, HandlerId, Input, List, MAX_DEPTH,
    MAX_NODES, MenuEntry, Node, Progress, Row, Section, Select, SelectOption, Text, Toggle, Tone,
    ViewEvent, ViewState, ViewTree, ViewUpdate, ViewValue, count_nodes,
};
