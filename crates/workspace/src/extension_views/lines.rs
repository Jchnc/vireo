//! A view's tree laid out as the lines it is scrolled through.
//!
//! The list that draws a view wants a flat run of lines, each of which it can measure and
//! draw on its own, so that ten thousand rows cost what the dozens in sight do. Sections
//! fold away and rows open and close, so what the lines are depends on what the person did,
//! which [`Memory`] holds. When a new tree arrives only the lines that changed are measured
//! again, and the scroll position stays.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use vireo_extensions::{Action, Children, HandlerId, Node, Row, Sort};

/// What the person did to a view that its tree does not say.
#[derive(Debug, Default)]
pub(super) struct Memory {
    /// Sections folded (`true`) or opened (`false`) by hand, by id.
    pub folded: HashMap<String, bool>,
    /// Rows opened (`true`) or closed (`false`) by hand, by id.
    pub opened: HashMap<String, bool>,
    /// The tab the person chose in tabs, by the id of the tabs.
    pub tabs: HashMap<String, String>,
    /// How far the person dragged the divider of a split, in pixels at a zoom of one from the
    /// start of the split, by the id of the split.
    pub splits: HashMap<String, f32>,
    /// How the person sorted a table, by its id.
    pub sorts: HashMap<String, Sort>,
}

impl Memory {
    /// Whether the section is folded away: as the person left it, or as it starts.
    fn is_folded(&self, id: &str, starts_folded: bool) -> bool {
        self.folded.get(id).copied().unwrap_or(starts_folded)
    }

    /// Whether the row shows its children: as the person left it, or as it starts.
    pub(super) fn is_open(&self, id: &str, starts_open: bool) -> bool {
        self.opened.get(id).copied().unwrap_or(starts_open)
    }
}

/// Whether `node` lays out panes that scroll by themselves, so that a page made of just it can
/// fill its tab. A stack is a column of the page's own, which scrolls with the page.
pub(super) fn is_container(node: &Node) -> bool {
    matches!(node, Node::Columns(_) | Node::Split(_) | Node::Tabs(_))
}

/// The ids of the tables of `nodes`, in the order they are drawn.
pub(super) fn table_ids(nodes: &[Node]) -> Vec<String> {
    fn walk(nodes: &[Node], found: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Table(table) => found.push(table.id.clone()),
                Node::Section(section) => walk(&section.children, found),
                Node::Stack(stack) => walk(&stack.children, found),
                Node::Columns(columns) => walk(&columns.children, found),
                Node::Split(split) => {
                    walk(&split.first, found);
                    walk(&split.second, found);
                }
                Node::Tabs(tabs) => {
                    for tab in &tabs.tabs {
                        walk(&tab.children, found);
                    }
                }
                Node::Field(field) => walk(&field.children, found),
                Node::Form(form) => walk(&form.children, found),
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(nodes, &mut found);
    found
}

/// The lines of the parts of the containers a view holds, by the name of the part.
pub(super) type Panes = HashMap<String, Arc<Vec<Line>>>;

/// The rows inside containers, in the order they are drawn, found by their id.
#[derive(Debug, Default)]
pub(super) struct Nested {
    rows: Vec<RowLine>,
    index: HashMap<String, usize>,
}

impl Nested {
    fn push(&mut self, row: RowLine) {
        self.index.insert(row.row.id.clone(), self.rows.len());
        self.rows.push(row);
    }

    /// The row `id`.
    pub(super) fn get(&self, id: &str) -> Option<&RowLine> {
        self.index.get(id).map(|&at| &self.rows[at])
    }

    /// Every row, in the order they are drawn.
    pub(super) fn iter(&self) -> impl Iterator<Item = &RowLine> {
        self.rows.iter()
    }

    /// Whether a row has this id.
    pub(super) fn contains(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }
}

/// The name of the part `part` of the container `id`.
pub(super) fn pane_key(id: &str, part: &str) -> String {
    format!("{id}\u{1f}{part}")
}

/// Lays out what the containers among `lines` hold, which are not lines of the view's own list:
/// the lines of each pane, and the rows in them, found by their id.
pub(super) fn collect(lines: &[Line], memory: &Memory) -> (Panes, Nested) {
    let (mut panes, mut nested) = (Panes::new(), Nested::default());
    for line in lines {
        if let Line::Block(node) = line {
            collect_node(node, memory, &mut panes, &mut nested);
        }
    }
    (panes, nested)
}

fn collect_node(node: &Node, memory: &Memory, panes: &mut Panes, nested: &mut Nested) {
    let mut pane = |id: &str, part: &str, nodes: &[Node]| {
        let lines = flatten(nodes, memory);
        for line in &lines {
            match line {
                Line::Row(row) => nested.push(row.clone()),
                Line::Block(inner) => collect_node(inner, memory, panes, nested),
                Line::Header(_) | Line::Drop(_) => {}
            }
        }
        panes.insert(pane_key(id, part), Arc::new(lines));
    };
    match node {
        Node::Stack(stack) => pane(&stack.id, "", &stack.children),
        Node::Columns(columns) => {
            for (at, child) in columns.children.iter().enumerate() {
                pane(&columns.id, &at.to_string(), std::slice::from_ref(child));
            }
        }
        Node::Split(split) => {
            pane(&split.id, "first", &split.first);
            pane(&split.id, "second", &split.second);
        }
        Node::Tabs(tabs) => {
            for tab in &tabs.tabs {
                pane(&tabs.id, &tab.key, &tab.children);
            }
        }
        Node::Field(field) => pane(&field.id, "", &field.children),
        Node::Form(form) => pane(&form.id, "", &form.children),
        _ => {}
    }
}

/// One line of a view.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Line {
    /// The header of a section.
    Header(Header),
    /// A row of a list.
    Row(RowLine),
    /// Any other element, drawn as it is.
    Block(Node),
    /// Where rows can be dropped on a list that has none.
    Drop(Arc<ListInfo>),
}

/// The header of a section: what the section is, without what it holds.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Header {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub count: Option<usize>,
    /// Whether the header folds the section.
    pub foldable: bool,
    pub open: bool,
    pub actions: Vec<Action>,
}

/// What a row's chevron shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Branch {
    /// No children.
    Leaf,
    /// Showing its children.
    Open,
    /// Hiding its children.
    Closed,
    /// Open, and waiting for its children to be read.
    Loading,
}

/// What a list says that holds for all of its rows.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct ListInfo {
    pub id: String,
    /// Whether several rows can be selected at once.
    pub multiple: bool,
    /// Runs with the key of the row, and of those selected with it, when the selection changes.
    pub select: Option<HandlerId>,
    /// Runs when rows are dragged to a place of the list.
    pub on_move: Option<HandlerId>,
    /// The lists of a group take rows from one another.
    pub group: Option<String>,
    /// The key the script gave the list.
    pub key: String,
}

/// A row of a list, with where it stands in it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RowLine {
    pub row: Arc<Row>,
    pub depth: usize,
    pub branch: Branch,
    /// Whether the list has rows with children, so that rows without keep the chevron's room.
    pub in_tree: bool,
    /// The list the row is in.
    pub list: Arc<ListInfo>,
}

/// The lines of `nodes`, top to bottom.
pub(super) fn flatten(nodes: &[Node], memory: &Memory) -> Vec<Line> {
    let mut lines = Vec::new();
    push_nodes(nodes, memory, &mut lines);
    lines
}

fn push_nodes(nodes: &[Node], memory: &Memory, lines: &mut Vec<Line>) {
    for node in nodes {
        match node {
            Node::Section(section) => {
                let open = !section.foldable || !memory.is_folded(&section.id, section.collapsed);
                lines.push(Line::Header(Header {
                    id: section.id.clone(),
                    title: section.title.clone(),
                    icon: section.icon.clone(),
                    count: section.count,
                    foldable: section.foldable,
                    open,
                    actions: section.actions.clone(),
                }));
                if open {
                    push_nodes(&section.children, memory, lines);
                }
            }
            Node::List(list) => {
                let in_tree = list
                    .rows
                    .iter()
                    .any(|row| !matches!(row.children, Children::None));
                let info = Arc::new(ListInfo {
                    id: list.id.clone(),
                    multiple: list.multiple,
                    select: list.on_select.clone(),
                    on_move: list.on_move.clone(),
                    group: list.group.clone(),
                    key: list.key.clone(),
                });
                // A list that takes rows has a place to drop them on while it has none.
                if list.rows.is_empty() && list.on_move.is_some() {
                    lines.push(Line::Drop(Arc::clone(&info)));
                }
                push_rows(&list.rows, 0, (in_tree, &info), memory, lines);
            }
            other => lines.push(Line::Block(other.clone())),
        }
    }
}

fn push_rows(
    rows: &[Arc<Row>],
    depth: usize,
    list: (bool, &Arc<ListInfo>),
    memory: &Memory,
    lines: &mut Vec<Line>,
) {
    for row in rows {
        let open = memory.is_open(&row.id, row.open);
        let branch = match (&row.children, open) {
            (Children::None, _) => Branch::Leaf,
            (Children::Loaded(_), true) => Branch::Open,
            (Children::Lazy, true) => Branch::Loading,
            (Children::Loaded(_) | Children::Lazy, false) => Branch::Closed,
        };
        lines.push(Line::Row(RowLine {
            row: Arc::clone(row),
            depth,
            branch,
            in_tree: list.0,
            list: Arc::clone(list.1),
        }));
        if let (Children::Loaded(children), true) = (&row.children, open) {
            push_rows(children, depth + 1, list, memory, lines);
        }
    }
}

/// What differs between two runs of lines: the range of `old` that was replaced and the
/// number of lines that replaced it. Nothing when they are the same. Lines that came first
/// and last in both are kept, which is what keeps a long list where it was scrolled to.
pub(super) fn changed(old: &[Line], new: &[Line]) -> Option<(Range<usize>, usize)> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    if head == old.len() && head == new.len() {
        return None;
    }
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    Some((head..old.len() - tail, new.len() - head - tail))
}

/// The line of the row `id`.
pub(super) fn find_row(lines: &[Line], id: &str) -> Option<usize> {
    lines
        .iter()
        .position(|line| matches!(line, Line::Row(row) if row.row.id == id))
}

/// The row line at `index`.
pub(super) fn row_at(lines: &[Line], index: usize) -> Option<&RowLine> {
    match lines.get(index)? {
        Line::Row(row) => Some(row),
        _ => None,
    }
}

/// The row line that is `by` rows from `from` (above when negative); the first or last row
/// when there is no `from`. Headers and other elements are stepped over.
pub(super) fn step_row(lines: &[Line], from: Option<usize>, by: isize) -> Option<usize> {
    let rows = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| match line {
            Line::Row(_) => Some(at),
            _ => None,
        });
    let rows: Vec<usize> = rows.collect();
    let last = rows.len().checked_sub(1)?;
    let target = match from.and_then(|from| rows.iter().position(|&at| at == from)) {
        Some(place) => place.saturating_add_signed(by).min(last),
        None if by < 0 => last,
        None => 0,
    };
    rows.get(target).copied()
}

/// The ids of the rows from the line `from` to the line `to`, both included, in either order,
/// that are in the list the first of them is in.
pub(super) fn rows_between(lines: &[Line], from: usize, to: usize) -> Vec<String> {
    let (top, bottom) = (from.min(to), from.max(to));
    let Some(within) = row_at(lines, from).map(|row| Arc::clone(&row.list)) else {
        return Vec::new();
    };
    lines[top..=bottom.min(lines.len().saturating_sub(1))]
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) if row.list.id == within.id => Some(row.row.id.clone()),
            _ => None,
        })
        .collect()
}

/// The ids of the rows of the list the row at `index` is in, top to bottom.
pub(super) fn rows_of_list(lines: &[Line], index: usize) -> Vec<String> {
    let Some(list) = row_at(lines, index).map(|row| Arc::clone(&row.list)) else {
        return Vec::new();
    };
    lines
        .iter()
        .filter_map(|line| match line {
            Line::Row(row) if row.list.id == list.id => Some(row.row.id.clone()),
            _ => None,
        })
        .collect()
}

/// The row the row at `index` is a child of.
pub(super) fn parent_row(lines: &[Line], index: usize) -> Option<usize> {
    let depth = row_at(lines, index)?.depth.checked_sub(1)?;
    (0..index)
        .rev()
        .find(|&at| row_at(lines, at).is_some_and(|row| row.depth == depth))
}

#[cfg(test)]
mod tests {
    use vireo_extensions::{List, Section, Text};

    use super::*;

    fn row(id: &str, children: Children) -> Arc<Row> {
        Arc::new(Row {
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
            children,
            open: false,
        })
    }

    fn leaf(id: &str) -> Arc<Row> {
        row(id, Children::None)
    }

    fn list(rows: Vec<Arc<Row>>) -> Node {
        Node::List(List {
            id: "list".to_owned(),
            rows,
            selected: None,
            on_select: None,
            multiple: false,
            on_move: None,
            group: None,
            key: "list".to_owned(),
        })
    }

    fn section(id: &str, collapsed: bool, children: Vec<Node>) -> Node {
        Node::Section(Section {
            id: id.to_owned(),
            title: id.to_owned(),
            icon: None,
            count: None,
            collapsed,
            foldable: true,
            actions: Vec::new(),
            children,
        })
    }

    fn ids(lines: &[Line]) -> Vec<&str> {
        lines
            .iter()
            .map(|line| match line {
                Line::Header(header) => header.id.as_str(),
                Line::Row(row) => row.row.id.as_str(),
                Line::Block(node) => node.id(),
                Line::Drop(list) => list.id.as_str(),
            })
            .collect()
    }

    #[test]
    fn open_rows_show_their_children_one_level_in() {
        let dir = row("dir", Children::Loaded(vec![leaf("a"), leaf("b")]));
        let nodes = [list(vec![dir, leaf("c")])];
        let mut memory = Memory::default();
        let closed = flatten(&nodes, &memory);
        assert_eq!(ids(&closed), ["dir", "c"]);
        memory.opened.insert("dir".to_owned(), true);
        let open = flatten(&nodes, &memory);
        assert_eq!(ids(&open), ["dir", "a", "b", "c"]);
        let Line::Row(child) = &open[1] else {
            panic!("a row");
        };
        assert_eq!((child.depth, child.branch), (1, Branch::Leaf));
        assert!(child.in_tree);
    }

    #[test]
    fn a_lazy_row_waits_for_its_children_once_opened() {
        let nodes = [list(vec![row("dir", Children::Lazy)])];
        let mut memory = Memory::default();
        let branch = |memory: &Memory| match &flatten(&nodes, memory)[0] {
            Line::Row(row) => row.branch,
            _ => panic!("a row"),
        };
        assert_eq!(branch(&memory), Branch::Closed);
        memory.opened.insert("dir".to_owned(), true);
        assert_eq!(branch(&memory), Branch::Loading);
    }

    #[test]
    fn a_list_without_branches_keeps_no_room_for_chevrons() {
        let lines = flatten(&[list(vec![leaf("a")])], &Memory::default());
        let Line::Row(row) = &lines[0] else {
            panic!("a row");
        };
        assert!(!row.in_tree);
    }

    #[test]
    fn a_folded_section_leaves_out_what_it_holds_and_the_person_wins_over_the_tree() {
        let nodes = [
            section("one", true, vec![list(vec![leaf("a")])]),
            section(
                "two",
                false,
                vec![Node::Text(Text {
                    id: "t".to_owned(),
                    content: "words".to_owned(),
                    spans: Vec::new(),
                    tone: None,
                    markdown: false,
                })],
            ),
        ];
        let mut memory = Memory::default();
        assert_eq!(ids(&flatten(&nodes, &memory)), ["one", "two", "t"]);
        memory.folded.insert("one".to_owned(), false);
        memory.folded.insert("two".to_owned(), true);
        assert_eq!(ids(&flatten(&nodes, &memory)), ["one", "a", "two"]);
    }

    #[test]
    fn only_the_lines_that_differ_are_replaced() {
        let lines = |names: &[&str]| {
            let rows = names.iter().map(|name| leaf(name)).collect();
            flatten(&[list(rows)], &Memory::default())
        };
        let before = lines(&["a", "b", "c", "d"]);
        assert_eq!(changed(&before, &before), None);
        assert_eq!(
            changed(&before, &lines(&["a", "x", "c", "d"])),
            Some((1..2, 1))
        );
        assert_eq!(
            changed(&before, &lines(&["a", "b", "c", "d", "e"])),
            Some((4..4, 1))
        );
        assert_eq!(changed(&before, &lines(&["a", "d"])), Some((1..3, 0)));
        assert_eq!(changed(&before, &lines(&[])), Some((0..4, 0)));
    }

    #[test]
    fn stepping_skips_what_is_not_a_row() {
        let nodes = [
            section("s", false, vec![list(vec![leaf("a"), leaf("b")])]),
            Node::Divider(vireo_extensions::Divider { id: "d".to_owned() }),
            list(vec![leaf("c")]),
        ];
        let lines = flatten(&nodes, &Memory::default());
        assert_eq!(ids(&lines), ["s", "a", "b", "d", "c"]);
        assert_eq!(step_row(&lines, None, 1), Some(1));
        assert_eq!(step_row(&lines, None, -1), Some(4));
        assert_eq!(step_row(&lines, Some(2), 1), Some(4));
        assert_eq!(step_row(&lines, Some(4), 1), Some(4));
        assert_eq!(step_row(&lines, Some(1), -1), Some(1));
        assert_eq!(step_row(&flatten(&[], &Memory::default()), None, 1), None);
    }

    #[test]
    fn a_range_stays_in_the_list_of_the_row_it_starts_at() {
        let named = |id: &str, rows: Vec<Arc<Row>>| {
            Node::List(List {
                id: id.to_owned(),
                rows,
                selected: None,
                on_select: None,
                multiple: true,
                on_move: None,
                group: None,
                key: id.to_owned(),
            })
        };
        let nodes = [
            named("one", vec![leaf("a"), leaf("b"), leaf("c")]),
            Node::Divider(vireo_extensions::Divider { id: "d".to_owned() }),
            named("two", vec![leaf("x"), leaf("y")]),
        ];
        let lines = flatten(&nodes, &Memory::default());
        assert_eq!(ids(&lines), ["a", "b", "c", "d", "x", "y"]);
        assert_eq!(rows_between(&lines, 0, 2), ["a", "b", "c"]);
        assert_eq!(rows_between(&lines, 2, 1), ["b", "c"]);
        // Reaching into the other list takes only what is in the first.
        assert_eq!(rows_between(&lines, 1, 5), ["b", "c"]);
        assert_eq!(rows_of_list(&lines, 4), ["x", "y"]);
        assert_eq!(rows_of_list(&lines, 3), Vec::<String>::new());
    }

    #[test]
    fn a_child_knows_its_parent() {
        let dir = row("dir", Children::Loaded(vec![leaf("a")]));
        let mut memory = Memory::default();
        memory.opened.insert("dir".to_owned(), true);
        let lines = flatten(&[list(vec![leaf("x"), dir])], &memory);
        assert_eq!(ids(&lines), ["x", "dir", "a"]);
        assert_eq!(parent_row(&lines, 2), Some(1));
        assert_eq!(parent_row(&lines, 1), None);
    }

    fn stack(id: &str, children: Vec<Node>) -> Node {
        Node::Stack(vireo_extensions::Stack {
            id: id.to_owned(),
            horizontal: false,
            gap: 8,
            padding: 0,
            align: vireo_extensions::Align::Start,
            wrap: false,
            children,
        })
    }

    #[test]
    fn what_a_container_holds_is_laid_out_in_panes_and_its_rows_are_found_by_id() {
        let split = Node::Split(vireo_extensions::Split {
            id: "split".to_owned(),
            horizontal: true,
            size: vireo_extensions::SplitSize::Share(500),
            min: 100,
            first: vec![stack("s", vec![list(vec![leaf("a"), leaf("b")])])],
            second: vec![list(vec![leaf("c")])],
        });
        let lines = flatten(&[split], &Memory::default());
        assert_eq!(ids(&lines), ["split"]);
        let (panes, nested) = collect(&lines, &Memory::default());
        let in_pane = |id: &str, part: &str| ids(&panes[&pane_key(id, part)]).len();
        assert_eq!(in_pane("split", "first"), 1);
        assert_eq!(in_pane("split", "second"), 1);
        // The stack in the first pane has a pane of its own, with the rows of its list.
        assert_eq!(in_pane("s", ""), 2);
        assert_eq!(
            nested
                .iter()
                .map(|row| row.row.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(nested.contains("b") && nested.get("c").is_some() && nested.get("z").is_none());
    }

    #[test]
    fn a_page_of_one_container_fills_its_tab_and_one_of_many_elements_does_not() {
        let columns = |id: &str| {
            Node::Columns(vireo_extensions::Columns {
                id: id.to_owned(),
                gap: 8,
                weights: Vec::new(),
                children: Vec::new(),
            })
        };
        let one = flatten(&[columns("a")], &Memory::default());
        assert!(matches!(&one[..], [Line::Block(node)] if is_container(node)));
        let many = flatten(&[columns("a"), columns("b")], &Memory::default());
        let plain = flatten(&[stack("a", Vec::new())], &Memory::default());
        assert!(!matches!(&plain[..], [Line::Block(node)] if is_container(node)));
        assert!(!matches!(&many[..], [Line::Block(node)] if is_container(node)));
    }

    #[test]
    fn a_list_that_takes_rows_and_has_none_has_a_place_to_drop_them() {
        let take = |rows: Vec<Arc<Row>>| {
            Node::List(List {
                id: "l".to_owned(),
                rows,
                selected: None,
                on_select: None,
                multiple: false,
                on_move: Some(Arc::from("l#on_move")),
                group: Some("cards".to_owned()),
                key: "l".to_owned(),
            })
        };
        let empty = flatten(&[take(Vec::new())], &Memory::default());
        assert!(matches!(&empty[..], [Line::Drop(list)] if list.group.as_deref() == Some("cards")));
        let full = flatten(&[take(vec![leaf("a")])], &Memory::default());
        assert_eq!(ids(&full), ["a"]);
    }

    /// What the window does with a tree of ten thousand rows, which is all it does: the lines of
    /// the rows in sight are drawn, and a tree that changed in one row measures one line.
    #[test]
    #[ignore = "timing"]
    fn timing_ten_thousand_rows() {
        use std::time::Instant;

        let rows = |label: &str| -> Vec<Arc<Row>> {
            (0..10_000)
                .map(|at| {
                    let mut row = (*leaf(&format!("r{at}"))).clone();
                    if at == 5_000 {
                        label.clone_into(&mut row.label);
                    }
                    Arc::new(row)
                })
                .collect()
        };
        let (before, after) = ([list(rows("a"))], [list(rows("b"))]);
        let memory = Memory::default();
        let started = Instant::now();
        let old = flatten(&before, &memory);
        let flattened = started.elapsed();
        let new = flatten(&after, &memory);
        let started = Instant::now();
        let replaced = changed(&old, &new);
        let compared = started.elapsed();
        println!(
            "10,000 rows: lay out {flattened:?}, find what changed {compared:?} ({replaced:?})"
        );
    }
}
