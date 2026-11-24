//! The completion menu: matching what was typed against the items a
//! language server sent, accepting one, and filling in the snippets some
//! of them are.

mod insert;
mod layout;
mod panel;
mod resolve;
mod snippet;

use std::ops::Range;

use vireo_editor_core::{Edit, TabStop};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, ScrollHandle, ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Task,
    UniformListScrollHandle, Window, anchored, deferred, div, point, px, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::{ActiveVireoTheme as _, color};

use self::insert::plan;
use self::layout::{Line, Viewport, place_menu, place_panel};
pub use self::resolve::ResolvedCompletion;
pub(super) use self::snippet::Snippet;
use super::word_at;
use crate::view::{EditorEvent, EditorView};
use vireo_ui::zoom::zoomed;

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
    /// A snippet, which has places to type in.
    Snippet,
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
    pub stops: Vec<TabStop>,
    /// Edits to make along with the insertion, such as adding an import.
    /// Byte ranges of the text the item was made for; they are made, with
    /// the insertion, as one undo step.
    pub additional_edits: Vec<Edit>,
    /// Tells the item to the window that resolves it, when the server can
    /// fill in more of it once it is selected.
    pub resolve: Option<u64>,
}

pub(super) struct CompletionMenu {
    pub(super) items: Vec<Completion>,
    /// Indices into `items` that match the typed prefix, best first.
    pub(super) visible: Vec<usize>,
    pub(super) selected: usize,
    /// Start of the word being completed.
    pub(super) start: usize,
    /// Whether the panel beside the menu may show the selected item; a list
    /// of the options of a placeholder has nothing to say about them.
    pub(super) docs: bool,
    pub(super) scroll: UniformListScrollHandle,
    /// How far the panel beside the menu is scrolled.
    pub(super) panel_scroll: ScrollHandle,
    /// The item last asked to be resolved, for as long as it is selected.
    pub(super) requested: Option<u64>,
    /// An item that was accepted before the server resolved it, and the
    /// wait for the answer.
    pub(super) pending: Option<(u64, Task<()>)>,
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
        // Accepting something that is no longer selected is not wanted.
        self.pending = None;
        self.scroll.scroll_to_item(row, strategy);
        self.panel_scroll.set_offset(point(px(0.0), px(0.0)));
    }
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
        self.show_menu(items, start, true, cx);
    }

    /// Shows `items` for the word that starts at `start`; an empty list
    /// closes the menu. `docs` says whether the items have a panel beside
    /// the list.
    pub(super) fn show_menu(
        &mut self,
        items: Vec<Completion>,
        start: usize,
        docs: bool,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            self.features.menu = None;
        } else {
            self.features.menu = Some(CompletionMenu {
                items,
                visible: Vec::new(),
                selected: 0,
                start,
                docs,
                scroll: UniformListScrollHandle::new(),
                panel_scroll: ScrollHandle::new(),
                requested: None,
                pending: None,
            });
            self.refilter();
            self.request_resolve(false, cx);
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
        // A selected default, as in a snippet's placeholder, is not typed.
        let end = self
            .editor()
            .selections()
            .newest()
            .range()
            .start
            .clamp(start, head);
        let typed = self.editor().buffer().slice(start..end).to_string();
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
        let word = word_at(&self.editor().buffer(), head);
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
        self.request_resolve(false, cx);
        cx.notify();
    }

    /// Inserts the selected completion in place of the word typed so far. An
    /// item the server has yet to resolve waits for it, for the edits that
    /// may come with it.
    pub(crate) fn accept_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.wait_for_resolve(window, cx) {
            return;
        }
        let Some(menu) = self.features.menu.take() else {
            return;
        };
        let Some(item) = menu.selected_item() else {
            return;
        };
        let head = self.editor().selections().newest().head;
        let start = item.replace.start.min(head);
        // The word may have grown past the requested range while typing.
        let end = word_at(&self.editor().buffer(), head).end.max(head);
        self.insert_item(item, start..end, window, cx);
    }

    /// Replaces the text in `replaced` with the text of `item`, lined up
    /// with the line it goes into, together with the edits that come with
    /// it. A snippet is then filled in from its first stop.
    pub(super) fn insert_item(
        &mut self,
        item: &Completion,
        replaced: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Lines after the first line up with the line the text goes into.
        let (base, unit) = {
            let editor = self.editor();
            let buffer = editor.buffer();
            let rope = buffer.rope();
            let line_start = rope.line_to_byte(rope.byte_to_line(replaced.start));
            let base: String = rope
                .byte_slice(line_start..replaced.start)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            let settings = editor.settings();
            let unit = if settings.insert_spaces {
                " ".repeat(settings.tab_width)
            } else {
                "\t".to_owned()
            };
            (base, unit)
        };
        let insertion = plan(item, replaced, &base, &unit);
        self.apply(window, cx, |editor| {
            // Edits that do not fit the text any more leave the item's own.
            if !editor.apply_edits(insertion.edits.clone()) {
                let main = insertion.edits[..1].to_vec();
                editor.apply_edits(main);
            }
            match insertion.stops.first() {
                Some(first) => {
                    let place = first.primary();
                    editor.set_cursor(place.start, false);
                    editor.set_cursor(place.end, true);
                }
                None => editor.set_cursor(insertion.at + insertion.text.len(), false),
            }
        });
        // A plain completion inside a snippet's stop keeps the snippet; its
        // stops follow the edit.
        self.begin_snippet(insertion.stops, cx);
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
        let docs = self.features.menu.as_ref().is_some_and(|menu| menu.docs);
        if docs && self.appearance.completion_docs {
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
                        .text_size(zoomed(13.0))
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
            CompletionKind::Variable | CompletionKind::Snippet | CompletionKind::Other => {
                return None;
            }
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
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: None,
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
