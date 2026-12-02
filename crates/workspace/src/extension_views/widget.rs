//! Widgets: views an extension draws between the lines of an editor.
//!
//! A widget is an [`ExtensionView`] on the surface [`Surface::Widget`]: the same tree, the same
//! elements and the same events as any view, laid out as one block that is as tall as what it
//! holds, with no list around it. The editor measures it and gives it the rows it needs, but only
//! while it is on screen; until then [`ExtensionView::widget_height`] says roughly how tall it
//! will be, so that the text below it is where it will be. The first time a widget is drawn it
//! tells its extension, which only then runs the function that describes it.

use vireo_editor_view::actions as editor;
use vireo_extensions::{Cell, InlineSpan, Node, ViewEvent};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::Escape;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::{
    Action, AnyElement, ClipboardItem, Context, Div, FocusHandle, InteractiveElement as _,
    IntoElement as _, KeyDownEvent, ParentElement as _, Stateful, Styled as _, Window, div, px,
};
use vireo_ui::loading::SkeletonRows;
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::zoom::zoomed;

use super::view::{ExtensionView, Status};

/// How far the text of a widget is in from the rule beside it, at a zoom of one.
const INSET: f32 = 10.0;

/// The size of the text of a widget as a part of the size of the code beside it, so that the
/// widget grows and shrinks with the text of the editor, by the zoom of the window and by the
/// mouse wheel alike.
const TEXT_SCALE: f32 = 0.9;

/// How tall the placeholder of a widget that has not been drawn yet is, in rows of text.
const WAITING_ROWS: usize = 2;

/// What a widget keeps beside what every view does.
pub(super) struct Widget {
    /// The focus of the editor the widget is in, which Escape gives back.
    pub(super) home: FocusHandle,
    /// A stop after the last control of the widget, so that Tab going on from the last control
    /// lands in it and leaves, where it would otherwise go round to the first.
    pub(super) end: FocusHandle,
    /// Whether the extension has been told that the widget is on screen.
    pub(super) seen: bool,
}

impl Widget {
    pub(super) fn new(home: FocusHandle, end: FocusHandle) -> Self {
        Self {
            home,
            end,
            seen: false,
        }
    }
}

impl ExtensionView {
    /// What holds the focus while anything in the widget does, and the stop after its last
    /// control, which the editor moves into with Tab; none for a view that is not a widget.
    pub(crate) fn widget_focus(&self) -> Option<(FocusHandle, FocusHandle)> {
        self.widget
            .as_ref()
            .map(|widget| (self.focus.clone(), widget.end.clone()))
    }

    /// Roughly how tall the widget will be, in pixels at a zoom of one; none while the extension
    /// has not drawn it.
    pub(crate) fn widget_height(&self) -> Option<f32> {
        let tree = self.tree.as_ref()?;
        Some(estimate(&tree.nodes) + 2.0 * PADDING)
    }

    /// The widget as an element: its lines one under the other beside a quiet rule, and a
    /// placeholder where it has not been drawn.
    pub(super) fn widget_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.tell_it_is_seen(window, cx);
        let theme = cx.theme().clone();
        let content = match self.status.clone() {
            Status::Waiting => SkeletonRows::new(WAITING_ROWS)
                .row_height(ROW)
                .py_1()
                .into_any_element(),
            Status::Failed(message) => h_flex()
                .py_1()
                .gap(zoomed(6.0))
                .text_color(theme.muted_foreground)
                .child(Icon::new(IconName::TriangleAlert).size(zoomed(12.0)))
                .child(message)
                .into_any_element(),
            Status::Ready => {
                let lines = self.lines.clone();
                let mut body = v_flex().w_full();
                for (ix, line) in lines.iter().enumerate() {
                    body = body.child(self.draw_line(ix, line, window, cx));
                }
                body.into_any_element()
            }
        };
        let menu = cx.weak_entity();
        let root = div()
            .id(self.id.as_str())
            .w_full()
            .py(zoomed(PADDING))
            .pl(zoomed(INSET))
            .pr(zoomed(6.0))
            .border_l_2()
            .border_color(theme.border)
            .track_focus(&self.focus)
            .text_size(px(vireo_ui::editor_font(window, cx).size * TEXT_SCALE))
            .text_color(theme.foreground)
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.give_back(window, cx)))
            .on_action(cx.listener(|this, _: &editor::Tab, window, cx| {
                this.step_through(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &editor::Outdent, window, cx| {
                this.step_through(false, window, cx);
            }))
            .on_key_down(cx.listener(Self::widget_key))
            .child(content)
            .children(
                self.widget
                    .as_ref()
                    .map(|widget| div().absolute().size_0().track_focus(&widget.end)),
            );
        let root = keep_from_editor(root);
        vireo_ui::menu::ContextMenuExt::context_menu(root, move |_, cx| {
            menu.update(cx, Self::widget_menu)
                .unwrap_or_else(|_| Menu::new())
        })
        .into_any_element()
    }

    /// Tells the extension, once, that the widget is drawn, which makes it describe it. This is
    /// done after the frame, as it sends an event.
    fn tell_it_is_seen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(widget) = self.widget.as_mut() else {
            return;
        };
        if std::mem::replace(&mut widget.seen, true) {
            return;
        }
        let this = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            this.update(cx, |view, cx| {
                view.emit(ViewEvent::Show, cx);
            })
            .ok();
        });
    }

    /// Escape in a field of the widget gives the keyboard back to the editor: the field says so
    /// as an action, and anything else in the widget as a key.
    fn widget_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            self.give_back(window, cx);
        }
    }

    /// Tab and Shift+Tab move through the controls of the widget, and out of it, back to the
    /// editor, after the last one or before the first.
    fn step_through(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(widget) = &self.widget else {
            return;
        };
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        // Past the last control, or before the first, is out of the widget.
        if !self.focus.contains_focused(window, cx) || widget.end.is_focused(window) {
            window.focus(&widget.home, cx);
        }
        cx.stop_propagation();
    }

    fn give_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(widget) = &self.widget {
            window.focus(&widget.home, cx);
            cx.stop_propagation();
        }
    }

    /// What the context menu of a widget offers.
    fn widget_menu(&mut self, cx: &mut Context<Self>) -> Menu {
        let text = self
            .tree
            .as_ref()
            .map(|tree| plain_text(&tree.nodes))
            .unwrap_or_default();
        let weak = cx.weak_entity();
        Menu::new().item(
            MenuItem::new("Copy")
                .icon(IconName::Copy)
                .disabled(text.is_empty())
                .on_view(&weak, move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }),
        )
    }
}

/// Keeps the editor from acting on what is typed in a widget. A field takes a key as its own
/// action first, and an action it does not use, such as Copy when nothing is selected or Enter in
/// a field of one line, goes on to the next binding of the key, which the editor has: it would
/// copy its own line, or break its own line, with the focus in a field below it.
fn keep_from_editor(root: Stateful<Div>) -> Stateful<Div> {
    fn hold<A: Action>(root: Stateful<Div>) -> Stateful<Div> {
        root.on_action(|_: &A, _, cx| cx.stop_propagation())
    }
    let root = hold::<editor::Newline>(root);
    let root = hold::<editor::Copy>(hold::<editor::Cut>(root));
    let root = hold::<editor::Paste>(hold::<editor::PastePlain>(root));
    let root = hold::<editor::SelectAll>(hold::<editor::Undo>(hold::<editor::Redo>(root)));
    let root = hold::<editor::Backspace>(hold::<editor::Delete>(root));
    hold::<editor::DeleteWordLeft>(hold::<editor::DeleteWordRight>(root))
}

/// How tall a row of a list or a line of text is, at a zoom of one.
const ROW: f32 = 24.0;
/// The space above and below a widget, at a zoom of one.
const PADDING: f32 = 4.0;
/// How tall a line of text is, and how many characters it holds, for the guess.
const TEXT_LINE: f32 = 18.0;
const TEXT_COLUMNS: usize = 90;
const CODE_LINE: f32 = 17.0;
const IMAGE: f32 = 120.0;
const CHART: f32 = 120.0;

/// How tall `nodes` are one under the other, in pixels at a zoom of one: a guess that is right
/// for text and rows, which is what stands in for the real height until the widget is drawn.
fn estimate(nodes: &[Node]) -> f32 {
    nodes.iter().map(node_height).sum()
}

fn node_height(node: &Node) -> f32 {
    match node {
        Node::Section(section) => ROW + estimate(&section.children),
        Node::List(list) => ROW * count_rows(&list.rows),
        Node::Text(text) => {
            let chars = text.content.chars().count();
            let lines = text
                .content
                .lines()
                .count()
                .max(chars.div_ceil(TEXT_COLUMNS))
                .max(1);
            TEXT_LINE * count(lines) + 4.0
        }
        Node::Markdown(markdown) => {
            TEXT_LINE * count(markdown.content.lines().count().max(1)) + 8.0
        }
        Node::Code(code) => CODE_LINE * count(code.content.lines().count().max(1)) + 12.0,
        Node::Image(image) => image.height.map_or(IMAGE, f32::from),
        Node::Chart(chart) => f32::from(chart.height).max(CHART / 2.0),
        Node::Table(table) => ROW * (count(table.rows.len()) + 1.0),
        Node::Tabs(tabs) => ROW + tabs.tabs.first().map_or(0.0, |tab| estimate(&tab.children)),
        Node::Stack(stack) if stack.horizontal => {
            stack.children.iter().map(node_height).fold(0.0, f32::max)
        }
        Node::Stack(stack) => estimate(&stack.children),
        Node::Columns(columns) => columns.children.iter().map(node_height).fold(0.0, f32::max),
        Node::Split(split) => estimate(&split.first).max(estimate(&split.second)),
        Node::Field(field) => ROW + estimate(&field.children),
        Node::Form(form) => estimate(&form.children) + ROW,
        Node::Empty(_) | Node::Stat(_) => 2.0 * ROW,
        Node::Divider(_) => 9.0,
        Node::Progress(_)
        | Node::Button(_)
        | Node::Link(_)
        | Node::Input(_)
        | Node::Toggle(_)
        | Node::Select(_)
        | Node::Badge(_)
        | Node::Kbd(_) => ROW,
    }
}

/// A count of lines or rows as a float, for sizes.
fn count(number: usize) -> f32 {
    f32::from(u16::try_from(number).unwrap_or(u16::MAX))
}

fn count_rows(rows: &[std::sync::Arc<vireo_extensions::Row>]) -> f32 {
    rows.iter()
        .map(|row| {
            1.0 + match &row.children {
                vireo_extensions::Children::Loaded(rows) if row.open => count_rows(rows),
                _ => 0.0,
            }
        })
        .sum()
}

/// What the person can read in `nodes`, one element to a line: what Copy puts on the clipboard.
pub(super) fn plain_text(nodes: &[Node]) -> String {
    let mut text = String::new();
    for node in nodes {
        gather(node, &mut text);
    }
    text.trim_end().to_owned()
}

fn gather(node: &Node, out: &mut String) {
    let write = |out: &mut String, text: &str| {
        if !text.is_empty() {
            out.push_str(text);
            out.push('\n');
        }
    };
    match node {
        Node::Text(text) if text.spans.is_empty() => write(out, &text.content),
        Node::Text(text) => {
            let joined: String = text
                .spans
                .iter()
                .map(|span| match span {
                    InlineSpan::Text(words) => words.text.as_str(),
                    InlineSpan::Link { label, .. } => label.as_str(),
                    InlineSpan::Badge(badge) => badge.label.as_str(),
                    InlineSpan::Kbd(kbd) => kbd.keys.as_str(),
                })
                .collect();
            write(out, &joined);
        }
        Node::Markdown(markdown) => write(out, &markdown.content),
        Node::Code(code) => write(out, &code.content),
        Node::Button(button) => write(out, &button.label),
        Node::Link(link) => write(out, &link.label),
        Node::Badge(badge) => write(out, &badge.label),
        Node::Kbd(kbd) => write(out, &kbd.keys),
        Node::Stat(stat) => write(out, &format!("{}: {}", stat.label, stat.value)),
        Node::Empty(empty) => write(out, &empty.title),
        Node::Image(image) => write(out, &image.alt),
        Node::Table(table) => {
            let header: Vec<&str> = table.columns.iter().map(|c| c.title.as_str()).collect();
            write(out, &header.join("\t"));
            for row in &table.rows {
                let cells: Vec<&str> = row
                    .cells
                    .iter()
                    .map(|cell: &Cell| cell.text.as_str())
                    .collect();
                write(out, &cells.join("\t"));
            }
        }
        Node::Section(section) => {
            write(out, &section.title);
            section.children.iter().for_each(|child| gather(child, out));
        }
        Node::List(list) => list.rows.iter().for_each(|row| write(out, &row.label)),
        Node::Stack(stack) => stack.children.iter().for_each(|child| gather(child, out)),
        Node::Columns(columns) => columns.children.iter().for_each(|child| gather(child, out)),
        Node::Field(field) => {
            write(out, &field.label);
            field.children.iter().for_each(|child| gather(child, out));
        }
        Node::Form(form) => form.children.iter().for_each(|child| gather(child, out)),
        Node::Split(split) => split
            .first
            .iter()
            .chain(&split.second)
            .for_each(|child| gather(child, out)),
        Node::Tabs(tabs) => tabs
            .tabs
            .iter()
            .flat_map(|tab| &tab.children)
            .for_each(|child| gather(child, out)),
        Node::Input(_)
        | Node::Toggle(_)
        | Node::Select(_)
        | Node::Progress(_)
        | Node::Divider(_)
        | Node::Chart(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use vireo_extensions::{Badge, Code, Divider, Stack, Text};

    use super::*;

    fn text(content: &str) -> Node {
        Node::Text(Text {
            id: content.to_owned(),
            content: content.to_owned(),
            spans: Vec::new(),
            tone: None,
            markdown: false,
        })
    }

    #[test]
    fn a_longer_paragraph_is_taller_and_a_stack_adds_up() {
        let short = estimate(&[text("one line")]);
        let long = estimate(&[text(&"word ".repeat(80))]);
        assert!(long > short, "{long} {short}");
        let stack = Node::Stack(Stack {
            id: "s".to_owned(),
            horizontal: false,
            gap: 0,
            padding: 0,
            align: vireo_extensions::Align::Start,
            wrap: false,
            children: vec![text("a"), text("b")],
        });
        assert!((estimate(&[stack]) - 2.0 * short).abs() < f32::EPSILON);
    }

    #[test]
    fn a_row_of_elements_is_as_tall_as_the_tallest() {
        let tall = text(&"line\n".repeat(4));
        let row = Node::Stack(Stack {
            id: "s".to_owned(),
            horizontal: true,
            gap: 0,
            padding: 0,
            align: vireo_extensions::Align::Start,
            wrap: false,
            children: vec![text("a"), tall.clone()],
        });
        assert!((estimate(&[row]) - estimate(&[tall])).abs() < f32::EPSILON);
    }

    #[test]
    fn copy_reads_what_is_written_one_element_to_a_line() {
        let nodes = vec![
            text("3 passed"),
            Node::Badge(Badge {
                id: "b".to_owned(),
                label: "ok".to_owned(),
                tone: None,
                icon: None,
            }),
            Node::Divider(Divider { id: "d".to_owned() }),
            Node::Code(Code {
                id: "c".to_owned(),
                content: "a = 1".to_owned(),
                language: None,
                first_line: None,
            }),
        ];
        assert_eq!(plain_text(&nodes), "3 passed\nok\na = 1");
    }
}
