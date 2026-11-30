//! The tree an extension's view is drawn from.
//!
//! Scripts build plain tables; [`build`](super::build) checks them and turns
//! them into this tree, which is all the interface sees. It holds no
//! functions: every handler is named by the id the script's function is
//! registered under, and the interface sends that id back with the event.
//! Everything is `Eq`, so a render that changes nothing is recognized and
//! costs the interface nothing.

use std::sync::Arc;

pub use crate::decoration::Tone;

use super::elements::{
    Badge, Chart, Code, Columns, Field, Form, Image, Kbd, Markdown, Span, Split, Stack, Stat,
    Table, Tabs,
};

/// The most nodes (sections, rows, controls) one render may produce.
pub const MAX_NODES: usize = 200_000;

/// The deepest nesting of sections and rows a render may have.
pub const MAX_DEPTH: usize = 32;

/// The longest text a node may carry, in bytes. Longer text is cut.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewTree {
    /// The elements, top to bottom.
    pub nodes: Vec<Node>,
}

/// The id a script's function is registered under; the interface sends it
/// back to name what was done.
pub type HandlerId = Arc<str>;

/// One element of a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// A titled group that can fold away.
    Section(Section),
    /// Rows, flat or nested.
    List(List),
    /// A paragraph.
    Text(Text),
    /// A button.
    Button(Button),
    /// An action in a line of its own, drawn as a link.
    Link(Link),
    /// A text field.
    Input(Input),
    /// An on/off switch.
    Toggle(Toggle),
    /// A choice of one among a few values.
    Select(Select),
    /// A bar that fills.
    Progress(Progress),
    /// What a view says when there is nothing to show.
    Empty(Empty),
    /// A thin line between two groups.
    Divider(Divider),
    /// Rows and columns that scroll, sort and select.
    Table(Table),
    /// Markdown, drawn as the preview draws it.
    Markdown(Markdown),
    /// A read-only block of highlighted code.
    Code(Code),
    /// An image.
    Image(Image),
    /// A line, area, bar or spark chart.
    Chart(Chart),
    /// Pill tabs, each with something to show.
    Tabs(Tabs),
    /// A group of elements in a line.
    Stack(Stack),
    /// Elements side by side that share the width.
    Columns(Columns),
    /// Two panes with a divider.
    Split(Split),
    /// A control with a label and a message.
    Field(Field),
    /// Fields laid out as a form.
    Form(Form),
    /// A short word or number in a pill.
    Badge(Badge),
    /// A key or a chord.
    Kbd(Kbd),
    /// A number that matters, with a label.
    Stat(Stat),
}

impl Node {
    /// The id of the node, unique in the tree.
    pub fn id(&self) -> &str {
        match self {
            Self::Section(node) => &node.id,
            Self::List(node) => &node.id,
            Self::Text(node) => &node.id,
            Self::Button(node) => &node.id,
            Self::Link(node) => &node.id,
            Self::Input(node) => &node.id,
            Self::Toggle(node) => &node.id,
            Self::Select(node) => &node.id,
            Self::Progress(node) => &node.id,
            Self::Empty(node) => &node.id,
            Self::Divider(node) => &node.id,
            Self::Table(node) => &node.id,
            Self::Markdown(node) => &node.id,
            Self::Code(node) => &node.id,
            Self::Image(node) => &node.id,
            Self::Chart(node) => &node.id,
            Self::Tabs(node) => &node.id,
            Self::Stack(node) => &node.id,
            Self::Columns(node) => &node.id,
            Self::Split(node) => &node.id,
            Self::Field(node) => &node.id,
            Self::Form(node) => &node.id,
            Self::Badge(node) => &node.id,
            Self::Kbd(node) => &node.id,
            Self::Stat(node) => &node.id,
        }
    }
}

/// A small icon button in the header of a view, beside the title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewTool {
    /// Lucide icon name.
    pub icon: String,
    /// What the button does, as its tip says.
    pub tooltip: String,
    /// Whether it ignores presses.
    pub disabled: bool,
    /// What it runs.
    pub action: ToolAction,
}

/// What a tool of a view's header runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolAction {
    /// The command with this id: one of the extension's, or one of Vireo's.
    Command(String),
    /// A function of the script, named by the id the interface sends back.
    Handler(HandlerId),
}

/// A button shown on the header of a section or the row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Lucide icon name.
    pub icon: String,
    /// What the button does, as its tip says.
    pub tooltip: String,
    /// Runs when the button is pressed.
    pub on_click: Option<HandlerId>,
}

/// A titled group of elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Unique id.
    pub id: String,
    /// The heading.
    pub title: String,
    /// Lucide icon name before the heading.
    pub icon: Option<String>,
    /// A count at the end of the header.
    pub count: Option<usize>,
    /// Whether the section starts folded; the user's choice wins afterwards.
    pub collapsed: bool,
    /// Whether the header folds the section.
    pub foldable: bool,
    /// Buttons shown while the pointer is on the header.
    pub actions: Vec<Action>,
    /// What the section holds.
    pub children: Vec<Node>,
}

/// Rows of a list or tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    /// Unique id.
    pub id: String,
    /// The rows, top to bottom.
    pub rows: Vec<Arc<Row>>,
    /// The id of the row that starts selected.
    pub selected: Option<String>,
    /// Runs with the key of the row, and the keys of every row selected, when the selection
    /// changes.
    pub on_select: Option<HandlerId>,
    /// Whether several rows can be selected at once, with the Ctrl and Shift keys.
    pub multiple: bool,
    /// Runs when rows are dragged to a place of the list: with the keys of the rows, the key of
    /// the row they were dropped on and whether they go before or after it, and the key of the
    /// list they came from. A list without one cannot be dropped on.
    pub on_move: Option<HandlerId>,
    /// Lists with the same group take rows from one another; a list alone in its group takes
    /// only its own.
    pub group: Option<String>,
    /// The key the script gave the list, which the lists of a group tell each other apart by.
    pub key: String,
}

/// A row of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Unique id in the tree.
    pub id: String,
    /// The key the script gave the row, unique in its list.
    pub key: String,
    /// The text of the row.
    pub label: String,
    /// Smaller, muted text after the label.
    pub description: Option<String>,
    /// Lucide icon name.
    pub icon: Option<String>,
    /// Short text in a pill at the end of the row.
    pub badge: Option<String>,
    /// How the label is tinted; none keeps the color of the text around it.
    pub tone: Option<Tone>,
    /// Buttons shown while the pointer is on the row.
    pub actions: Vec<Action>,
    /// The entries of the context menu.
    pub menu: Vec<MenuEntry>,
    /// Runs when the row is clicked or entered.
    pub on_click: Option<HandlerId>,
    /// The rows below this one.
    pub children: Children,
    /// Whether a row with children starts open; the user's choice wins afterwards.
    pub open: bool,
}

/// The rows below a row. A row is shared, so a view that is drawn again keeps the rows
/// that did not change without copying them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Children {
    /// A leaf.
    #[default]
    None,
    /// Children given with the row. May be empty.
    Loaded(Vec<Arc<Row>>),
    /// Children read when the row is first opened.
    Lazy,
}

/// An entry of a row's context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    /// A line between two groups of entries.
    Separator,
    /// An entry that runs a function.
    Item {
        /// The text.
        label: String,
        /// Lucide icon name.
        icon: Option<String>,
        /// Whether the entry is drawn as a destructive one.
        danger: bool,
        /// Runs when the entry is chosen.
        on_click: Option<HandlerId>,
    },
}

/// A paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// Unique id.
    pub id: String,
    /// The words, with `**bold**`, `_italic_` and `` `code` `` when `markdown`. Empty when the
    /// paragraph is given as `spans`.
    pub content: String,
    /// A paragraph that holds more than words: links, badges and keys among them.
    pub spans: Vec<Span>,
    /// How it is tinted; none keeps the color of the text around it.
    pub tone: Option<Tone>,
    /// Whether the content is read as the small markdown subset.
    pub markdown: bool,
}

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonKind {
    /// The one thing to do.
    Primary,
    /// An ordinary button.
    #[default]
    Secondary,
    /// A button without a box.
    Ghost,
}

/// A button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    /// Unique id.
    pub id: String,
    /// The text.
    pub label: String,
    /// Lucide icon name before the text.
    pub icon: Option<String>,
    /// How it looks.
    pub kind: ButtonKind,
    /// Whether it ignores presses.
    pub disabled: bool,
    /// Runs when it is pressed.
    pub on_click: Option<HandlerId>,
}

/// A text field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// Unique id.
    pub id: String,
    /// The text to set. A field without one keeps what the person typed.
    pub value: Option<String>,
    /// What an empty field says.
    pub placeholder: String,
    /// Whether it is drawn as a search field.
    pub search: bool,
    /// Whether it ignores typing.
    pub disabled: bool,
    /// Runs with the text after every change.
    pub on_change: Option<HandlerId>,
    /// Runs with the text when Enter is pressed.
    pub on_submit: Option<HandlerId>,
}

/// An action in a line of its own, drawn as a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Unique id.
    pub id: String,
    /// The text.
    pub label: String,
    /// Lucide icon name before the text.
    pub icon: Option<String>,
    /// Whether it ignores presses.
    pub disabled: bool,
    /// Runs when it is pressed.
    pub on_click: Option<HandlerId>,
}

/// An on/off switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toggle {
    /// Unique id.
    pub id: String,
    /// What it switches.
    pub label: String,
    /// Whether it is on.
    pub value: bool,
    /// Whether it ignores presses.
    pub disabled: bool,
    /// Runs with the new state when it is pressed.
    pub on_change: Option<HandlerId>,
}

/// A choice of one value among a few.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Select {
    /// Unique id.
    pub id: String,
    /// The chosen value.
    pub value: Option<String>,
    /// What it says while none is chosen.
    pub placeholder: String,
    /// The values and what they are called.
    pub options: Vec<SelectOption>,
    /// Whether it ignores the pointer.
    pub disabled: bool,
    /// Runs with the chosen value.
    pub on_change: Option<HandlerId>,
}

/// One choice of a [`Select`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectOption {
    /// What the script gets back.
    pub value: String,
    /// What the person reads.
    pub label: String,
}

/// A bar that fills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// Unique id.
    pub id: String,
    /// How full it is, in thousandths; `None` for work of unknown length.
    pub permille: Option<u16>,
    /// A line above the bar.
    pub label: Option<String>,
}

/// What a view says when there is nothing to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empty {
    /// Unique id.
    pub id: String,
    /// Lucide icon name.
    pub icon: Option<String>,
    /// The short line.
    pub title: String,
    /// What to do about it.
    pub hint: Option<String>,
    /// A button, the one way out.
    pub action: Option<Button>,
}

/// A thin line between two groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divider {
    /// Unique id.
    pub id: String,
}

/// The number of nodes, rows included, a tree holds.
pub fn count_nodes(tree: &ViewTree) -> usize {
    tree.nodes.iter().map(node_count).sum()
}

fn node_count(node: &Node) -> usize {
    1 + match node {
        Node::Section(section) => section.children.iter().map(node_count).sum(),
        Node::List(list) => list.rows.iter().map(|row| row_count(row)).sum(),
        Node::Table(table) => table.rows.len(),
        Node::Tabs(tabs) => tabs
            .tabs
            .iter()
            .flat_map(|tab| &tab.children)
            .map(node_count)
            .sum(),
        Node::Stack(Stack { children, .. })
        | Node::Columns(Columns { children, .. })
        | Node::Field(Field { children, .. })
        | Node::Form(Form { children, .. }) => children.iter().map(node_count).sum(),
        Node::Split(split) => split
            .first
            .iter()
            .chain(&split.second)
            .map(node_count)
            .sum(),
        _ => 0,
    }
}

fn row_count(row: &Row) -> usize {
    1 + match &row.children {
        Children::Loaded(rows) => rows.iter().map(|row| row_count(row)).sum(),
        Children::None | Children::Lazy => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(id: &str) -> Row {
        Row {
            id: id.to_owned(),
            key: id.to_owned(),
            label: id.to_owned(),
            description: None,
            icon: None,
            badge: None,
            tone: None,
            actions: Vec::new(),
            menu: Vec::new(),
            on_click: None,
            children: Children::None,
            open: false,
        }
    }

    #[test]
    fn nodes_count_rows_at_every_depth() {
        let mut parent = leaf("a");
        parent.children = Children::Loaded(vec![Arc::new(leaf("a/b")), Arc::new(leaf("a/c"))]);
        let tree = ViewTree {
            nodes: vec![Node::List(List {
                id: "list".to_owned(),
                rows: vec![Arc::new(parent), Arc::new(leaf("d"))],
                selected: None,
                on_select: None,
                multiple: false,
                on_move: None,
                group: None,
                key: "list".to_owned(),
            })],
        };
        assert_eq!(count_nodes(&tree), 5);
    }
}
