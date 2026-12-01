//! Interfaces that extensions describe and Vireo draws.
//!
//! A script never draws. It registers a render function for a view declared
//! in `extension.toml` and returns a tree of elements built with `vireo.ui`;
//! the interface draws that tree with its own widgets, so an extension's view
//! follows the theme and the zoom and looks like the views Vireo ships. All of
//! it runs on the extension's thread. What crosses to the interface is an
//! immutable [`ViewTree`], and only when it changed; what comes back is a
//! [`ViewEvent`] naming the function to run.

mod api;
mod build;
mod elements;
mod runtime;
mod surface;
mod tree;
mod widgets;

use std::sync::Arc;

pub(crate) use api::{pages_table, ui_table, views_table, webview_table};
pub use elements::{
    Align, Badge, Cell, Chart, ChartKind, Code, Column, Columns, Field, Form, Height, Image,
    ImageSource, Kbd, Markdown, Num, Series, Sort, Span, Split, SplitSize, Stack, Stat, TabItem,
    Table, TableRow, Tabs, TextSpan,
};
pub(crate) use runtime::ViewRuntime;
pub(crate) use surface::base_of;
pub use tree::{
    Action, Button, ButtonKind, Children, Divider, Empty, HandlerId, Input, Link, List, MAX_DEPTH,
    MAX_NODES, MenuEntry, Node, Progress, Row, Section, Select, SelectOption, Text, Toggle,
    ToolAction, ViewTool, ViewTree, count_nodes,
};
pub(crate) use widgets::{MAX_WIDGETS, WidgetSource};

/// What the interface tells an extension about one of its views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewEvent {
    /// The view came on screen. The first one makes the script draw it.
    Show,
    /// The person opened or closed a row whose children are read when needed.
    Expand {
        /// Id of the row.
        row: String,
        /// Whether it is open now.
        open: bool,
    },
    /// The person used an element that has a function.
    Run {
        /// The id the function was registered under, from the tree.
        handler: String,
        /// What the function is called with.
        value: ViewValue,
    },
}

/// The argument of a function an element runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewValue {
    /// None: a button was pressed.
    None,
    /// The text of a field, or the value of a choice.
    Text(String),
    /// The state of a switch.
    Bool(bool),
    /// A row was used: its key, and the keys of every row that is selected with it.
    Keys {
        /// The row the person used.
        key: String,
        /// The selected rows, in the order of the list; just `key` when one is.
        keys: Vec<String>,
    },
    /// Rows were dragged to a place of a list.
    Move {
        /// The keys of the rows dragged, in the order of the list they came from.
        keys: Vec<String>,
        /// The key of the row they were dropped on; none when the list has no row there.
        target: Option<String>,
        /// Whether they go after that row; before it otherwise.
        after: bool,
        /// The key of the list they came from.
        from: String,
    },
}

/// What the interface has to show of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewState {
    /// The tree to draw.
    Ready(Arc<ViewTree>),
    /// The render function failed; this says why.
    Failed(String),
}

/// A view's new state, sent to the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewUpdate {
    /// Id of the extension.
    pub extension: String,
    /// Id of the view.
    pub view: String,
    /// The number of the latest event of the interface that is reflected
    /// here. The interface does not overwrite a field it has sent text from
    /// while an event of that field is still on its way.
    pub handled: u64,
    /// The state.
    pub state: ViewState,
}
