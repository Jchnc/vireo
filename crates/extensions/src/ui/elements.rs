//! The richer elements of a view or a page: tables, charts, markdown, layouts and the rest.
//!
//! They sit beside the elements of [`tree`](super::tree) and follow the same rules: plain data
//! with no functions in it (a handler is the id the script's function is registered under),
//! `Eq`, so that a render that changes nothing is recognized and costs the interface nothing.

use std::sync::Arc;

use super::tree::{Button, HandlerId, MenuEntry, Node, Tone};

/// A number the tree can compare for equality: the bits of a finite `f64`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Num(u64);

impl Num {
    /// The number `value`; `None` for one that is not finite.
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then(|| Self((value + 0.0).to_bits()))
    }

    /// The number as a float.
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

/// How the content of a cell or a stack sits along its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    /// At the start: the left for text.
    #[default]
    Start,
    /// In the middle.
    Center,
    /// At the end: the right for numbers.
    End,
}

/// A piece of a paragraph that has more than words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    /// Words, with how they are drawn.
    Text(TextSpan),
    /// A link that runs a function.
    Link {
        /// The text.
        label: String,
        /// Lucide icon name before the text.
        icon: Option<String>,
        /// Whether it ignores presses.
        disabled: bool,
        /// Runs when it is pressed.
        on_click: Option<HandlerId>,
    },
    /// A short word or number in a pill.
    Badge(Badge),
    /// A key or a chord, drawn as keys are.
    Kbd(Kbd),
}

/// Words and how they are drawn.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextSpan {
    /// The words.
    pub text: String,
    /// Whether they are bold.
    pub bold: bool,
    /// Whether they are italic.
    pub italic: bool,
    /// Whether they are drawn as code.
    pub code: bool,
    /// How they are tinted; none keeps the color around them.
    pub tone: Option<Tone>,
}

/// A column of a [`Table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// The key the rows give their cells under.
    pub key: String,
    /// The heading.
    pub title: String,
    /// The width in pixels at a zoom of one; the columns without one share the rest.
    pub width: Option<u16>,
    /// Where the cells sit.
    pub align: Align,
    /// Whether the heading sorts the table.
    pub sortable: bool,
}

/// One cell of a [`Table`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cell {
    /// What it says.
    pub text: String,
    /// How it is tinted; none keeps the color of the row.
    pub tone: Option<Tone>,
    /// Lucide icon name before the text.
    pub icon: Option<String>,
    /// Whether the text is drawn in a pill.
    pub badge: bool,
    /// What sorts it, when that is a number rather than its words.
    pub number: Option<Num>,
}

/// A row of a [`Table`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableRow {
    /// Unique in the table.
    pub key: String,
    /// One cell for each column, in the order of the columns.
    pub cells: Vec<Cell>,
    /// How the text of the row is tinted.
    pub tone: Option<Tone>,
}

/// How a table is sorted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sort {
    /// The key of the column.
    pub column: String,
    /// Whether the largest comes first.
    pub descending: bool,
}

/// How tall a table is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Height {
    /// As tall as its rows, up to a screenful; longer tables scroll inside.
    #[default]
    Fit,
    /// All the room it is given.
    Fill,
    /// This many pixels at a zoom of one.
    Pixels(u16),
}

/// Rows and columns that scroll, sort and select.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// Unique id.
    pub id: String,
    /// The columns, left to right.
    pub columns: Vec<Column>,
    /// The rows in the order the script gave them.
    pub rows: Vec<Arc<TableRow>>,
    /// The key of the row that starts selected.
    pub selected: Option<String>,
    /// Whether several rows can be selected at once.
    pub multiple: bool,
    /// How the table starts sorted; what the person chooses wins afterwards.
    pub sort: Option<Sort>,
    /// How tall it is.
    pub height: Height,
    /// What it says without rows.
    pub empty: Option<String>,
    /// Runs with the key of the row and of those selected with it, when the selection changes.
    pub on_select: Option<HandlerId>,
    /// Runs with the same, when a row is clicked or Enter is pressed on it.
    pub on_click: Option<HandlerId>,
    /// Runs with the key of the column and whether it is descending, when the person sorts.
    pub on_sort: Option<HandlerId>,
    /// The entries of the context menu of a row.
    pub menu: Vec<MenuEntry>,
}

/// Markdown, drawn as the preview draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Markdown {
    /// Unique id.
    pub id: String,
    /// The source.
    pub content: String,
    /// Runs with the address of a link the interface does not follow by itself.
    pub on_link: Option<HandlerId>,
}

/// A block of code, read-only and highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// Unique id.
    pub id: String,
    /// The code.
    pub content: String,
    /// The language to highlight in, as Vireo names it.
    pub language: Option<String>,
    /// The number of the first line, when the lines are numbered.
    pub first_line: Option<u32>,
}

/// Where the pixels of an image come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageSource {
    /// A file in the extension's own folder.
    Extension(String),
    /// A file in the open project.
    Project(String),
    /// An SVG the script wrote.
    Svg(String),
    /// A PNG or JPEG the script made.
    Bytes(Arc<[u8]>),
}

/// An image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Unique id.
    pub id: String,
    /// Where it is read from.
    pub source: ImageSource,
    /// What it shows, for when it cannot be drawn.
    pub alt: String,
    /// Width in pixels at a zoom of one; its own, up to the room there is, when left out.
    pub width: Option<u16>,
    /// Height in pixels at a zoom of one.
    pub height: Option<u16>,
    /// Whether a click toggles between fitting the room and the image's own size.
    pub zoomable: bool,
}

/// How a chart draws its numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChartKind {
    /// A line through the points.
    #[default]
    Line,
    /// A line with the area under it tinted.
    Area,
    /// A bar for each point.
    Bar,
    /// A line with no axes, the size of a word.
    Spark,
}

/// A series of numbers of a [`Chart`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    /// What it is called.
    pub name: String,
    /// The numbers, left to right.
    pub values: Vec<Num>,
    /// How it is tinted; the accent for the first and the other tones after it when none.
    pub tone: Option<Tone>,
}

/// A line, area, bar or spark chart in the colors of the theme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chart {
    /// Unique id.
    pub id: String,
    /// How it draws.
    pub kind: ChartKind,
    /// The series.
    pub series: Vec<Series>,
    /// What each position along the bottom is called.
    pub labels: Vec<String>,
    /// Height in pixels at a zoom of one.
    pub height: u16,
    /// The smallest value the vertical axis shows, when not the smallest there is.
    pub min: Option<Num>,
    /// The largest value it shows.
    pub max: Option<Num>,
    /// A word after the numbers on the axis, such as `%`.
    pub unit: Option<String>,
}

/// One tab of a [`Tabs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabItem {
    /// Unique among the tabs.
    pub key: String,
    /// The name.
    pub label: String,
    /// Lucide icon name before the name.
    pub icon: Option<String>,
    /// A short word or number after the name.
    pub badge: Option<String>,
    /// What the tab shows.
    pub children: Vec<Node>,
}

/// Pill tabs, each with something to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tabs {
    /// Unique id.
    pub id: String,
    /// The tabs.
    pub tabs: Vec<TabItem>,
    /// The key of the tab that is shown; what the person chooses wins when left out.
    pub selected: Option<String>,
    /// Runs with the key of the tab the person chose.
    pub on_change: Option<HandlerId>,
}

/// A group of elements laid out in a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    /// Unique id.
    pub id: String,
    /// Whether it lays out left to right.
    pub horizontal: bool,
    /// Space between the elements, in pixels at a zoom of one.
    pub gap: u8,
    /// Space around them.
    pub padding: u8,
    /// Where they sit across the line.
    pub align: Align,
    /// Whether a horizontal stack goes on below when it is full.
    pub wrap: bool,
    /// What it holds.
    pub children: Vec<Node>,
}

/// Elements side by side that share the width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Columns {
    /// Unique id.
    pub id: String,
    /// Space between the columns.
    pub gap: u8,
    /// How much of the width each column takes, relative to the others; one for every column
    /// that has no weight.
    pub weights: Vec<u16>,
    /// One element for each column.
    pub children: Vec<Node>,
}

/// Two panes with a divider the person drags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// Unique id.
    pub id: String,
    /// Whether the panes are side by side; one above the other otherwise.
    pub horizontal: bool,
    /// How much the first pane starts with: a share of the whole in thousandths, or pixels.
    pub size: SplitSize,
    /// The least either pane keeps, in pixels at a zoom of one.
    pub min: u16,
    /// The first pane, left or above.
    pub first: Vec<Node>,
    /// The second pane.
    pub second: Vec<Node>,
}

/// The size a split's first pane starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSize {
    /// A share of the whole, in thousandths.
    Share(u16),
    /// Pixels at a zoom of one.
    Pixels(u16),
}

/// A control with a label, a hint and a message about what was entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// Unique id.
    pub id: String,
    /// What the control is for.
    pub label: String,
    /// A quiet line under the control.
    pub hint: Option<String>,
    /// What is wrong with the value, in the color of errors; the hint gives way to it.
    pub error: Option<String>,
    /// Whether a mark says the value is needed.
    pub required: bool,
    /// The control, and anything that goes with it.
    pub children: Vec<Node>,
}

/// Fields laid out as a form: labels above their controls, a comfortable width and the buttons
/// at the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// Unique id.
    pub id: String,
    /// What it holds.
    pub children: Vec<Node>,
    /// The buttons at the end, the one to press first.
    pub actions: Vec<Button>,
}

/// A short word or number in a pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    /// Unique id.
    pub id: String,
    /// The text.
    pub label: String,
    /// How it is tinted.
    pub tone: Option<Tone>,
    /// Lucide icon name before the text.
    pub icon: Option<String>,
}

/// A key or a chord, drawn as keys are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kbd {
    /// Unique id.
    pub id: String,
    /// The keys, such as `Ctrl+Shift+P`.
    pub keys: String,
}

/// A number that matters, with a label above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stat {
    /// Unique id.
    pub id: String,
    /// What it measures.
    pub label: String,
    /// The number, written as it is shown.
    pub value: String,
    /// How it changed, such as `+12%`.
    pub delta: Option<String>,
    /// How the change is tinted.
    pub tone: Option<Tone>,
    /// A quiet line under it.
    pub hint: Option<String>,
    /// How it moved lately, drawn beside it as a spark.
    pub spark: Vec<Num>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_that_is_not_finite_is_refused_and_zero_has_one_form() {
        assert!(Num::new(f64::NAN).is_none());
        assert!(Num::new(f64::INFINITY).is_none());
        assert_eq!(Num::new(0.0), Num::new(-0.0));
        assert_eq!(Num::new(2.5).map(Num::get), Some(2.5));
    }
}
