//! The completion menu: matching what was typed against the items a
//! language server sent, accepting one, and filling in the snippets some
//! of them are.

mod layout;
mod panel;

use std::ops::Range;

use vireo_editor_core::TextChange;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, ScrollHandle, ScrollStrategy, StatefulInteractiveElement as _, Styled as _,
    UniformListScrollHandle, Window, anchored, deferred, div, point, px, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::{ActiveVireoTheme as _, color};

use self::layout::{Line, Viewport, place_menu, place_panel};
use super::word_at;
use crate::syntax::map_forward;
use crate::view::{EditorEvent, EditorView};

const MENU_ROWS: usize = 10;
const MENU_ROW_HEIGHT: f32 = 24.0;
const MENU_WIDTH: f32 = 420.0;

/// What a [`Completion`] inserts, which picks its color in the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    /// A function or method.
    Function,
    /// A type, class, struct, enum or interface.
    Type,
    /// A variable, parameter or field.
    Variable,
    /// A constant or enum member.
    Constant,
    /// A language keyword.
    Keyword,
    /// A module or namespace.
    Module,
    /// A property or field.
    Property,
    /// Anything else.
    Other,
}

/// What is written about a completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionDocs {
    /// Markdown, drawn with its formatting.
    Markdown(String),
    /// Plain text, drawn as it is written.
    Plain(String),
}

impl CompletionDocs {
    /// The text, as it was given.
    pub fn text(&self) -> &str {
        match self {
            Self::Markdown(text) | Self::Plain(text) => text,
        }
    }
}

/// One entry of the completion menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Text shown in the menu.
    pub label: String,
    /// Extra information shown beside the label, such as a signature.
    pub detail: Option<String>,
    /// What the entry does, shown with its whole signature in the panel
    /// beside the menu while the entry is selected.
    pub documentation: Option<CompletionDocs>,
    /// What the entry is.
    pub kind: CompletionKind,
    /// Text matched against what was typed.
    pub filter_text: String,
    /// Text that replaces `replace`.
    pub insert_text: String,
    /// Byte range of the text the entry replaces when accepted, from its
    /// start up to the cursor at the time of the request.
    pub replace: Range<usize>,
    /// A snippet's tab stops in `insert_text`, in the order Tab visits
    /// them; the first is selected on insertion. Empty leaves the cursor
    /// after the text.
    pub tab_stops: Vec<Range<usize>>,
}

/// A snippet being filled in: its tab stops, kept in place as the text
/// changes, and the one the cursor is in.
pub(super) struct Snippet {
    stops: Vec<Range<usize>>,
    current: usize,
    /// Buffer version the stops refer to.
    version: u64,
}

pub(super) struct CompletionMenu {
    pub(super) items: Vec<Completion>,
    /// Indices into `items` that match the typed prefix, best first.
    pub(super) visible: Vec<usize>,
    pub(super) selected: usize,
    /// Start of the word being completed.
    pub(super) start: usize,
    pub(super) scroll: UniformListScrollHandle,
    /// How far the panel beside the menu is scrolled.
    pub(super) panel_scroll: ScrollHandle,
}

impl CompletionMenu {
    /// The place in `items` of the item the selection is on.
    pub(super) fn selected_index(&self) -> Option<usize> {
        self.visible.get(self.selected).copied()
    }

    /// The item the selection is on.
    pub(super) fn selected_item(&self) -> Option<&Completion> {
        self.items.get(self.selected_index()?)
    }

    /// Moves the selection to `row`, which shows in the list and, from its
    /// top, in the panel.
    fn select(&mut self, row: usize, strategy: ScrollStrategy) {
        self.selected = row;
        self.scroll.scroll_to_item(row, strategy);
        self.panel_scroll.set_offset(point(px(0.0), px(0.0)));
    }
}

/// Where a snippet stop lies after `changes`: text typed at either edge
/// joins it, so an empty stop grows with what is typed into it.
fn map_stop(stop: &Range<usize>, changes: &[TextChange]) -> Range<usize> {
    let mut start = stop.start;
    for change in changes {
        if start == change.start {
            continue;
        }
        if start >= change.old_end {
            start = start - change.old_end + change.new_end;
        } else if start > change.start {
            start = change.start;
        }
    }
    start..map_forward(stop.end, changes).max(start)
}

/// `text` with `base` added after each line break and tabs turned into
/// `unit`, with `stops` (byte ranges of `text`) moved to match.
fn indent_insertion(
    text: &str,
    stops: &[Range<usize>],
    base: &str,
    unit: &str,
) -> (String, Vec<Range<usize>>) {
    if !text.contains(['\n', '\t']) {
        return (text.to_owned(), stops.to_vec());
    }
    let mut out = String::with_capacity(text.len() + base.len() * 4);
    // Where each byte of `text`, and its end, lands in `out`.
    let mut moved = Vec::with_capacity(text.len() + 1);
    for c in text.chars() {
        for _ in 0..c.len_utf8() {
            moved.push(out.len());
        }
        match c {
            '\n' => {
                out.push('\n');
                out.push_str(base);
            }
            '\t' => out.push_str(unit),
            c => out.push(c),
        }
    }
    moved.push(out.len());
    let at = |offset: usize| moved.get(offset).copied().unwrap_or(out.len());
    let stops = stops
        .iter()
        .map(|stop| at(stop.start)..at(stop.end))
        .collect();
    (out, stops)
}

/// Indices of `items` matching `typed`: prefix matches first, then
/// subsequence matches, each keeping the provider's order.
fn filter(items: &[Completion], typed: &str) -> Vec<usize> {
    if typed.is_empty() {
        return (0..items.len()).collect();
    }
    let typed = typed.to_lowercase();
    // What was typed in full first, then what starts with it, then what
    // holds its letters in order; the server's order within each.
    let mut exact = Vec::new();
    let mut prefix = Vec::new();
    let mut fuzzy = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let text = item.filter_text.to_lowercase();
        if text == typed {
            exact.push(index);
        } else if text.starts_with(&typed) {
            prefix.push(index);
        } else {
            let mut chars = text.chars();
            if typed.chars().all(|c| chars.any(|t| t == c)) {
                fuzzy.push(index);
            }
        }
    }
    exact.extend(prefix);
    exact.extend(fuzzy);
    exact
}

impl EditorView {
    /// Asks for completions at the newest cursor.
    pub(crate) fn request_completions(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let offset = self.editor().selections().newest().head;
        cx.emit(EditorEvent::CompletionRequested { offset, trigger });
    }

    /// What Ctrl+Space does: asks for completions, or, with the list open,
    /// shows or hides the panel beside it.
    pub(crate) fn complete_or_toggle_docs(&mut self, cx: &mut Context<Self>) {
        if !self.features.menu_open() {
            self.request_completions(None, cx);
            return;
        }
        self.appearance.completion_docs = !self.appearance.completion_docs;
        cx.emit(EditorEvent::CompletionDocsToggled {
            visible: self.appearance.completion_docs,
        });
        cx.notify();
    }

    /// Shows completions for the word at the newest cursor; an empty list
    /// closes the menu.
    pub fn show_completions(&mut self, items: Vec<Completion>, cx: &mut Context<Self>) {
        let head = self.editor().selections().newest().head;
        let start = items
            .iter()
            .map(|item| item.replace.start)
            .min()
            .unwrap_or(head)
            .min(head);
        if items.is_empty() {
            self.features.menu = None;
        } else {
            self.features.menu = Some(CompletionMenu {
                items,
                visible: Vec::new(),
                selected: 0,
                start,
                scroll: UniformListScrollHandle::new(),
                panel_scroll: ScrollHandle::new(),
            });
            self.refilter();
        }
        cx.notify();
    }

    pub(crate) fn refilter(&mut self) {
        let head = self.editor().selections().newest().head;
        let Some(start) = self.features.menu.as_ref().map(|menu| menu.start) else {
            return;
        };
        if head < start {
            self.features.menu = None;
            return;
        }
        let typed = self.editor().buffer().slice(start..head).to_string();
        if let Some(menu) = self.features.menu.as_mut() {
            menu.visible = filter(&menu.items, &typed);
            menu.select(0, ScrollStrategy::Top);
            if menu.visible.is_empty() {
                self.features.menu = None;
            }
        }
    }

    /// Closes the menu when the cursor left the word being completed.
    pub(crate) fn close_menu_if_left(&mut self) {
        let head = self.editor().selections().newest().head;
        let word = word_at(self.editor().buffer(), head);
        if let Some(menu) = &self.features.menu
            && (head < menu.start || word.start > menu.start)
        {
            self.features.menu = None;
        }
    }

    /// Moves the menu selection by `delta` rows, wrapping around.
    pub(crate) fn move_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.features.menu.as_mut() else {
            return;
        };
        let len = menu.visible.len().cast_signed();
        let row = (menu.selected.cast_signed() + delta)
            .rem_euclid(len)
            .cast_unsigned();
        menu.select(row, ScrollStrategy::Nearest);
        cx.notify();
    }

    /// Inserts the selected completion in place of the word typed so far.
    pub(crate) fn accept_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.features.menu.take() else {
            return;
        };
        let Some(item) = menu
            .visible
            .get(menu.selected)
            .map(|&index| menu.items[index].clone())
        else {
            return;
        };
        let head = self.editor().selections().newest().head;
        let start = item.replace.start.min(head);
        // The word may have grown past the requested range while typing.
        let end = word_at(self.editor().buffer(), head).end.max(head);
        // Lines after the first line up with the line the text goes into.
        let (insert_text, tab_stops) = {
            let editor = self.editor();
            let rope = editor.buffer().rope();
            let line_start = rope.line_to_byte(rope.byte_to_line(start));
            let base: String = rope
                .byte_slice(line_start..start)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let settings = editor.settings();
            let unit = if settings.insert_spaces {
                " ".repeat(settings.tab_width)
            } else {
                "\t".to_owned()
            };
            indent_insertion(&item.insert_text, &item.tab_stops, &base, &unit)
        };
        let stops: Vec<Range<usize>> = tab_stops
            .iter()
            .map(|stop| start + stop.start..start + stop.end)
            .collect();
        self.apply(window, cx, |editor| {
            editor.set_cursor(start, false);
            editor.set_cursor(end, true);
            editor.insert(&insert_text);
            if let Some(first) = stops.first() {
                editor.set_cursor(first.start, false);
                editor.set_cursor(first.end, true);
            }
        });
        // A plain completion inside a snippet's stop keeps the snippet; its
        // stops follow the edit.
        if stops.len() > 1 {
            self.features.snippet = Some(Snippet {
                stops,
                current: 0,
                version: self.editor().buffer().version(),
            });
        }
    }

    /// Moves to the next (or previous) tab stop of the snippet being filled
    /// in. Returns whether it did; the snippet ends when its last stop is
    /// reached, when the cursor has left the current stop, or when its
    /// stops can no longer be followed.
    pub(crate) fn step_snippet(
        &mut self,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_snippet();
        let Some(mut snippet) = self.features.snippet.take() else {
            return false;
        };
        let head = self.editor().selections().newest().head;
        let current = &snippet.stops[snippet.current];
        if head < current.start || head > current.end {
            return false;
        }
        let next = if forward {
            snippet.current + 1
        } else if let Some(previous) = snippet.current.checked_sub(1) {
            previous
        } else {
            // Already at the first stop: stay there.
            self.features.snippet = Some(snippet);
            return true;
        };
        let Some(stop) = snippet.stops.get(next).cloned() else {
            return false;
        };
        self.apply(window, cx, |editor| {
            editor.set_cursor(stop.start, false);
            editor.set_cursor(stop.end, true);
        });
        snippet.current = next;
        if next + 1 < snippet.stops.len() {
            self.features.snippet = Some(snippet);
        }
        true
    }

    /// Moves the snippet's stops through the edits made since they were
    /// placed. The snippet ends when they cannot be followed or the cursor
    /// has left it.
    pub(crate) fn sync_snippet(&mut self) {
        let Some(mut snippet) = self.features.snippet.take() else {
            return;
        };
        let buffer = self.editor().buffer();
        if snippet.version != buffer.version() {
            let Some(changes) = buffer.changes_since(snippet.version) else {
                return;
            };
            for stop in &mut snippet.stops {
                *stop = map_stop(stop, &changes);
            }
            snippet.version = buffer.version();
        }
        let head = self.editor().selections().newest().head;
        let start = snippet.stops.iter().map(|stop| stop.start).min();
        let end = snippet.stops.iter().map(|stop| stop.end).max();
        if start
            .zip(end)
            .is_some_and(|(start, end)| (start..=end).contains(&head))
        {
            self.features.snippet = Some(snippet);
        }
    }

    /// The placeholders of the snippet being filled in that Tab has yet to
    /// reach or can go back to: every stop but the current one and the
    /// final cursor position.
    pub(crate) fn snippet_placeholders(&self) -> Vec<Range<usize>> {
        let Some(snippet) = &self.features.snippet else {
            return Vec::new();
        };
        let last = snippet.stops.len().saturating_sub(1);
        snippet
            .stops
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != snippet.current && *index != last)
            .map(|(_, stop)| stop.clone())
            .collect()
    }

    /// Stops following the snippet being filled in.
    pub(crate) fn end_snippet(&mut self) -> bool {
        self.features.snippet.take().is_some()
    }

    /// The completion menu and, beside it, the panel with the documentation
    /// of the selected item, for the line at `line`; both stay clear of it.
    pub(super) fn render_completion(
        &mut self,
        line: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(layout) = self.layout else {
            return Vec::new();
        };
        let size = window.viewport_size();
        let viewport = Viewport {
            width: size.width.as_f32(),
            height: size.height.as_f32(),
        };
        let line = Line {
            x: line.x.as_f32(),
            y: line.y.as_f32(),
            height: layout.line_height,
        };
        let place = place_menu(line, (MENU_WIDTH, self.menu_height()), viewport);
        let at = point(px(place.frame.x), px(place.frame.y));
        let mut popups = vec![self.render_menu(at, cx)];
        if self.appearance.completion_docs {
            let colors = kind_colors(cx);
            let tint = self
                .features
                .menu
                .as_ref()
                .and_then(CompletionMenu::selected_item)
                .and_then(|item| colors(item.kind));
            popups.extend(self.render_panel(place_panel(place, viewport), tint, cx));
        }
        popups
    }

    /// Height of the completion menu for its current items.
    pub(super) fn menu_height(&self) -> f32 {
        let rows = self
            .features
            .menu
            .as_ref()
            .map_or(0, |menu| menu.visible.len().min(MENU_ROWS));
        #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
        let rows = rows as f32;
        rows * MENU_ROW_HEIGHT + 8.0
    }

    pub(super) fn render_menu(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let mono = cx.theme().mono_font_family.clone();
        let Some(menu) = self.features.menu.as_ref() else {
            return div().into_any_element();
        };
        let height = self.menu_height();
        let scroll = menu.scroll.clone();
        let count = menu.visible.len();
        let colors = kind_colors(cx);

        let list = uniform_list(
            "completions",
            count,
            cx.processor(move |this, range: Range<usize>, _window, cx| {
                let theme = cx.theme().clone();
                let Some(menu) = this.features.menu.as_ref() else {
                    return Vec::new();
                };
                range
                    .filter_map(|row| {
                        let item = &menu.items[*menu.visible.get(row)?];
                        let selected = row == menu.selected;
                        let label_color = colors(item.kind).unwrap_or(theme.foreground);
                        let tint = colors(item.kind);
                        let element = ListRow::new(("completion", row))
                            .mx_1()
                            .selected(selected)
                            .icon(Icon::new(item.kind.icon()))
                            .when_some(tint, ListRow::icon_color)
                            .label(div().text_color(label_color).child(item.label.clone()))
                            .when_some(
                                item.detail.clone().filter(|detail| *detail != item.label),
                                |row, detail| row.detail(detail).detail_end(),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(menu) = this.features.menu.as_mut() {
                                    menu.selected = row;
                                }
                                this.accept_completion(window, cx);
                            }));
                        Some(element.into_any_element())
                    })
                    .collect()
            }),
        )
        .track_scroll(&scroll)
        .h(px(height - 8.0));

        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("completion-menu")
                        .occlude()
                        .w(px(MENU_WIDTH))
                        .h(px(height))
                        .py_1()
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(6.0))
                        .shadow_lg()
                        .font_family(mono)
                        .text_size(px(13.0))
                        .child(list),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// Menu label color per completion kind, from the syntax theme.
fn kind_colors(cx: &Context<EditorView>) -> impl Fn(CompletionKind) -> Option<Hsla> + 'static {
    let theme = cx.vireo_theme().clone();
    move |kind| {
        let key = match kind {
            CompletionKind::Function => "function",
            CompletionKind::Type | CompletionKind::Module => "type",
            CompletionKind::Constant => "constant",
            CompletionKind::Keyword => "keyword",
            CompletionKind::Property => "property",
            CompletionKind::Variable | CompletionKind::Other => return None,
        };
        theme
            .syntax
            .get(key)
            .and_then(|style| style.color)
            .map(|value| color(value).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Other,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            tab_stops: Vec::new(),
        }
    }

    #[test]
    fn prefix_matches_come_before_fuzzy_ones() {
        let items = [
            item("unwrap_or"),
            item("map"),
            item("as_mut"),
            item("Unwrap"),
        ];
        assert_eq!(filter(&items, "un"), [0, 3]);
        assert_eq!(filter(&items, "mu"), [2]);
        assert_eq!(filter(&items, ""), [0, 1, 2, 3]);
        assert_eq!(filter(&items, "zz"), Vec::<usize>::new());
    }

    #[test]
    fn typing_into_a_stop_grows_it() {
        let typed = |at: usize, len: usize| TextChange {
            start: at,
            old_end: at,
            new_end: at + len,
            start_point: vireo_editor_core::Point { row: 0, column: at },
            old_end_point: vireo_editor_core::Point { row: 0, column: at },
            new_end_point: vireo_editor_core::Point {
                row: 0,
                column: at + len,
            },
        };
        assert_eq!(map_stop(&(4..4), &[typed(4, 3)]), 4..7);
        assert_eq!(map_stop(&(4..6), &[typed(1, 2)]), 6..8);
        assert_eq!(map_stop(&(4..6), &[typed(9, 2)]), 4..6);
    }

    #[test]
    fn snippets_line_up_with_their_line() {
        let (text, stops) =
            indent_insertion("for x in y {\n\tbody\n}", &[4..5, 14..18], "    ", "    ");
        assert_eq!(text, "for x in y {\n        body\n    }");
        assert_eq!(&text[stops[0].clone()], "x");
        assert_eq!(&text[stops[1].clone()], "body");
        let (text, stops) = indent_insertion("plain", &[0..1, 5..5], "  ", "\t");
        assert_eq!((text.as_str(), stops), ("plain", vec![0..1, 5..5]));
    }

    #[test]
    fn exact_matches_come_first() {
        let items = [
            item("format!"),
            item("format_args!"),
            item("for"),
            item("FromIterator"),
        ];
        assert_eq!(filter(&items, "for"), [2, 0, 1, 3]);
    }
}
