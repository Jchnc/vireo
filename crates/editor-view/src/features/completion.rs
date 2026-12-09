//! The completion menu: matching what was typed against the items a
//! language server sent, accepting one, and filling in the snippets some
//! of them are.

mod emmet;
mod insert;
mod layout;
mod panel;
mod rank;
mod resolve;
mod snippet;

use std::ops::Range;

use vireo_editor_core::{Edit, TabStop};
use vireo_ui::FileIcon;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, ScrollHandle, ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Task,
    UniformListScrollHandle, Window, anchored, div, point, px, uniform_list,
};
use vireo_ui::list::{ListRow, STATUS_BAR_HEIGHT};
use vireo_ui::overlay::overlay;
use vireo_ui::surface::{Surface, popover};
use vireo_ui::{ActiveVireoTheme as _, color};

use self::insert::plan;
use self::layout::{Line, Viewport, place_menu, place_panel};
use self::rank::rank;
pub use self::resolve::ResolvedCompletion;
pub(super) use self::snippet::Snippet;
use crate::view::{EditorEvent, EditorView};
use vireo_ui::zoom::{self, zoomed};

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
    /// An abbreviation Emmet expands, which has places to type in.
    Emmet,
    /// A color, which the menu shows as a swatch of it when it can be drawn.
    Color,
    /// A file, which the menu shows with the icon its name has.
    File,
    /// A line of a file, which a reference can point at.
    Line,
    /// A code action, in the list of what can be done at the cursor.
    Action,
    /// Anything else.
    Other,
}

/// One entry of the list of code actions: what it does, and what kind of action it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeActionItem {
    /// What the action does, as the language server titles it.
    pub title: String,
    /// What kind of action it is, such as a quick fix; empty when it is none worth saying.
    pub kind: String,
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
    /// Whether the server wants the entry selected first when it matches, as for the item
    /// that most likely fits.
    pub preselect: bool,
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
    /// Whether the menu completes a whole token, such as a path, rather than a word: it stays
    /// open through the punctuation in it and closes at a space.
    pub(super) token: bool,
    /// Whether the menu lists the code actions at the cursor, which are the window's to carry
    /// out: choosing one tells it which, and any edit or move of the cursor closes the list.
    pub(super) choose: bool,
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

    /// Whether the menu of completions is on show.
    #[must_use]
    pub fn completion_open(&self) -> bool {
        self.features.menu_open() && !self.features.choosing()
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
        self.show_menu(items, (start, true, false), cx);
    }

    /// Shows completions for the token, such as a path, that ends at the cursor and whose text
    /// to complete starts at `from`: the menu stays open through its punctuation and closes at
    /// a space. The items are already chosen and ordered for what was typed, and each replaces
    /// what its `replace` says, which may reach back before `from`; an edit asks for them again
    /// with [`EditorEvent::CompletionRequested`].
    pub fn show_token_completions(
        &mut self,
        items: Vec<Completion>,
        from: usize,
        cx: &mut Context<Self>,
    ) {
        self.show_menu(items, (from, false, true), cx);
    }

    /// Shows `items` for the word that starts at `start`; an empty list
    /// closes the menu. `docs` says whether the items have a panel beside
    /// the list, and `token` whether they complete a whole token such as a
    /// path (the three are given as `(start, docs, token)`).
    pub(super) fn show_menu(
        &mut self,
        items: Vec<Completion>,
        (start, docs, token): (usize, bool, bool),
        cx: &mut Context<Self>,
    ) {
        // Even an empty list may be filled by the abbreviation before the cursor.
        self.features.menu = Some(CompletionMenu {
            items,
            visible: Vec::new(),
            selected: 0,
            start,
            docs,
            token,
            choose: false,
            scroll: UniformListScrollHandle::new(),
            panel_scroll: ScrollHandle::new(),
            requested: None,
            pending: None,
        });
        self.refilter();
        if self.features.menu.is_some() {
            self.request_resolve(false, cx);
        }
        cx.notify();
    }

    /// Lists the code actions `items` under the line of the cursor, where `Ctrl+.` and the
    /// lightbulb ask for them; choosing one asks the window to carry it out with
    /// [`EditorEvent::CodeActionChosen`]. An empty list closes the menu.
    pub fn show_code_actions(&mut self, items: Vec<CodeActionItem>, cx: &mut Context<Self>) {
        let head = self.editor().selections().newest().head;
        self.features.menu = (!items.is_empty()).then(|| {
            let items: Vec<Completion> = items
                .into_iter()
                .map(|item| Completion {
                    label: item.title,
                    detail: Some(item.kind).filter(|kind| !kind.is_empty()),
                    documentation: None,
                    kind: CompletionKind::Action,
                    filter_text: String::new(),
                    insert_text: String::new(),
                    replace: head..head,
                    stops: Vec::new(),
                    additional_edits: Vec::new(),
                    resolve: None,
                    preselect: false,
                })
                .collect();
            CompletionMenu {
                visible: (0..items.len()).collect(),
                items,
                selected: 0,
                start: head,
                docs: false,
                token: false,
                choose: true,
                scroll: UniformListScrollHandle::new(),
                panel_scroll: ScrollHandle::new(),
                requested: None,
                pending: None,
            }
        });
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
        // What stands for the abbreviation before the cursor is made anew with every edit.
        let emmet = self
            .features
            .menu
            .as_ref()
            .is_some_and(|menu| !menu.token && !menu.choose)
            .then(|| self.emmet_item())
            .flatten();
        if let Some(menu) = self.features.menu.as_mut() {
            menu.items.retain(|item| item.kind != CompletionKind::Emmet);
            menu.items.extend(emmet);
            menu.visible = if menu.token || menu.choose {
                // Already chosen and ordered for what was typed.
                (0..menu.items.len()).collect()
            } else {
                rank(&menu.items, &typed)
            };
            menu.select(0, ScrollStrategy::Top);
            if menu.visible.is_empty() {
                self.features.menu = None;
            }
        }
    }

    /// Closes the menu when the cursor left the word being completed.
    pub(crate) fn close_menu_if_left(&mut self) {
        let head = self.editor().selections().newest().head;
        let word = self.word_at(head);
        let left = self.features.menu.as_ref().is_some_and(|menu| {
            head < menu.start
                || if menu.choose {
                    // The list is for the place it was asked at.
                    head != menu.start
                } else if menu.token {
                    self.editor()
                        .buffer()
                        .slice(menu.start..head)
                        .chars()
                        .any(char::is_whitespace)
                } else {
                    word.start > menu.start
                }
        });
        if left {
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

    /// Closes the list of code actions and tells the window which one is chosen.
    fn choose_code_action(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.features.menu.take() else {
            return;
        };
        if let Some(index) = menu.selected_index() {
            cx.emit(EditorEvent::CodeActionChosen { index });
        }
        cx.notify();
    }

    /// Inserts the selected completion in place of the word typed so far. An
    /// item the server has yet to resolve waits for it, for the edits that
    /// may come with it.
    pub(crate) fn accept_completion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.features.choosing() {
            self.choose_code_action(cx);
            return;
        }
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
        let end = if menu.token || item.kind == CompletionKind::Emmet {
            head
        } else {
            self.word_at(head).end.max(head)
        };
        self.insert_item(item, start..end, window, cx);
    }

    /// What one level of indentation is in this document: spaces or a tab.
    pub(super) fn indent_unit(&self) -> String {
        let editor = self.editor();
        let settings = editor.settings();
        if settings.insert_spaces {
            " ".repeat(settings.tab_width)
        } else {
            "\t".to_owned()
        }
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
        let base: String = {
            let editor = self.editor();
            let buffer = editor.buffer();
            let rope = buffer.rope();
            let line_start = rope.line_to_byte(rope.byte_to_line(replaced.start));
            rope.byte_slice(line_start..replaced.start)
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect()
        };
        let unit = self.indent_unit();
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
        // The places are worked out in the sizes the interface is written in, and scaled after.
        let scale = zoom::factor();
        let size = window.viewport_size();
        let viewport = Viewport {
            // The title bar and the tabs are not covered.
            top: zoom::unscale(layout.bounds.top().as_f32()),
            width: zoom::unscale(size.width.as_f32()),
            // The status bar is not covered.
            height: zoom::unscale(size.height.as_f32()) - STATUS_BAR_HEIGHT,
        };
        let line = Line {
            x: zoom::unscale(line.x.as_f32()),
            y: zoom::unscale(line.y.as_f32()),
            height: zoom::unscale(layout.line_height),
        };
        let place = place_menu(line, (MENU_WIDTH, self.menu_height()), viewport);
        let frame = place.scaled(scale).frame;
        let at = point(px(frame.x), px(frame.y));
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
            if let Some(panel) = place_panel(place, line, viewport) {
                popups.extend(self.render_panel(panel.scaled(scale), tint, cx));
            }
        }
        popups
    }

    /// Height of the completion menu for its current items, before the zoom.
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
        let mono = self.code_font(cx);
        let Some(menu) = self.features.menu.as_ref() else {
            return div().into_any_element();
        };
        let height = self.menu_height();
        let scroll = menu.scroll.clone();
        let count = menu.visible.len();
        let code = !menu.choose;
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
                        // A file has the icon its name has, in the color of it.
                        let file = (item.kind == CompletionKind::File)
                            .then(|| FileIcon::of_name(&item.label, cx));
                        let tint = match &file {
                            Some(file) => file.color(cx),
                            None => colors(item.kind),
                        };
                        let element = ListRow::new(("completion", row))
                            .w_full()
                            .selected(selected);
                        // A color is shown as itself, in the place of the icon.
                        let element =
                            match swatch_of(item) {
                                Some(swatch) => element.swatch(swatch),
                                None => element
                                    .icon(file.as_ref().map_or_else(
                                        || Icon::new(item.kind.icon()),
                                        FileIcon::glyph,
                                    ))
                                    .when_some(tint, ListRow::icon_color),
                            };
                        let element = element
                            .label(div().text_color(label_color).child(item.label.clone()))
                            .when_some(
                                item.detail.clone().filter(|detail| *detail != item.label),
                                |row, detail| {
                                    // What a line says follows its number.
                                    if item.kind == CompletionKind::Line {
                                        row.detail(detail)
                                    } else {
                                        row.detail(detail).detail_end()
                                    }
                                },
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
        .h(zoomed(height - 8.0));

        overlay(
            anchored()
                .position(position)
                .snap_to_window_with_margin(zoomed(8.0)),
            vireo_ui::motion::appear(
                popover(
                div().id("completion-menu").occlude(),
                &theme,
                Surface::Large,
            )
                        .w(zoomed(MENU_WIDTH))
                        .h(zoomed(height))
                        // The same inset all round, so that the selected row's highlight
                        // stands off the border on both sides.
                        .p_1()
                        // Code actions are sentences, not code.
                        .when(code, |menu| menu.font(mono))
                        .text_size(zoomed(13.0))
                        .child(list),
                "completion-in",
                cx,
            ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// The color an entry stands for, when it can be drawn: the entry is a color and names it, or
/// is a variable or a constant whose value, which its detail tells, is one.
fn swatch_of(item: &Completion) -> Option<Hsla> {
    let value = match item.kind {
        CompletionKind::Color => item
            .detail
            .as_deref()
            .filter(|detail| vireo_language::web::color_of(detail).is_some())
            .unwrap_or(&item.label),
        CompletionKind::Variable | CompletionKind::Constant => item.detail.as_deref()?,
        _ => return None,
    };
    let [red, green, blue, alpha] = vireo_language::web::color_of(value)?;
    // What is see-through all through has nothing to show.
    (alpha > 0).then(|| color(vireo_theme::Color::rgba(red, green, blue, alpha)).into())
}

/// Menu label color per completion kind, from the syntax theme.
fn kind_colors(cx: &Context<EditorView>) -> impl Fn(CompletionKind) -> Option<Hsla> + 'static {
    let theme = cx.vireo_theme().clone();
    move |kind| {
        let key = match kind {
            CompletionKind::Function => "function",
            CompletionKind::Type | CompletionKind::Module => "type",
            CompletionKind::Constant | CompletionKind::Color => "constant",
            CompletionKind::Keyword => "keyword",
            CompletionKind::Property => "property",
            CompletionKind::Variable
            | CompletionKind::Snippet
            | CompletionKind::Emmet
            | CompletionKind::File
            | CompletionKind::Line
            | CompletionKind::Action
            | CompletionKind::Other => {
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

    fn item(kind: CompletionKind, label: &str, detail: Option<&str>) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: detail.map(str::to_owned),
            documentation: None,
            kind,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        }
    }

    fn drawn(item: &Completion) -> Option<[f32; 4]> {
        swatch_of(item).map(|color| {
            let rgba = vireo_ui::gpui::Rgba::from(color);
            [rgba.r, rgba.g, rgba.b, rgba.a]
        })
    }

    #[test]
    fn a_color_is_drawn_as_the_color_it_names() {
        let red = item(CompletionKind::Color, "red", None);
        assert_eq!(drawn(&red), Some([1.0, 0.0, 0.0, 1.0]));
        // A detail that is a color is the one drawn, as for a server that names colors by roles.
        let accent = item(CompletionKind::Color, "accent", Some("#00ff00"));
        assert_eq!(drawn(&accent), Some([0.0, 1.0, 0.0, 1.0]));
        for name in ["currentcolor", "transparent", "rgba(0, 0, 0, 0)", "accent"] {
            assert_eq!(
                drawn(&item(CompletionKind::Color, name, None)),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn a_variable_holding_a_color_shows_it_and_other_things_show_nothing() {
        let variable = item(CompletionKind::Variable, "--brand", Some("#3b82f6"));
        assert!(swatch_of(&variable).is_some());
        let constant = item(CompletionKind::Constant, "$ink", Some("rgb(10 20 30)"));
        assert!(swatch_of(&constant).is_some());
        let size = item(CompletionKind::Variable, "--gap", Some("12px"));
        assert!(swatch_of(&size).is_none());
        // A word that happens to be a color, in anything but a color, is a word.
        assert!(swatch_of(&item(CompletionKind::Keyword, "red", None)).is_none());
        assert!(swatch_of(&item(CompletionKind::Function, "red", Some("#fff"))).is_none());
    }
}
