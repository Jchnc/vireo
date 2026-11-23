//! Language features shown in the editor: diagnostics, completion and hover.
//!
//! The view knows nothing about where these come from. It asks through
//! [`EditorEvent`]s and is answered through plain methods, so a language
//! server, a linter or a test can drive it alike.

use std::ops::Range;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use vireo_editor_core::{Buffer, TextChange};
use vireo_language::Syntax;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Anchor, AnyElement, App, Bounds, Context, FontStyle, FontWeight, HighlightStyle, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Task,
    UniformListScrollHandle, Window, anchored, deferred, div, font, point, px, size, uniform_list,
};
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::syntax::{Languages, map_forward};
use crate::view::{EditorEvent, EditorView};

const HOVER_DELAY: Duration = Duration::from_millis(350);
const MENU_ROWS: usize = 10;
const MENU_ROW_HEIGHT: f32 = 24.0;
const MENU_WIDTH: f32 = 420.0;
const POPUP_MAX_WIDTH: f32 = 560.0;
const POPUP_MAX_HEIGHT: f32 = 340.0;

/// How serious a [`Diagnostic`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// Something that is wrong.
    Error,
    /// Something that is likely wrong.
    Warning,
    /// A remark.
    Information,
    /// A suggestion.
    Hint,
}

/// A problem reported for a range of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Byte range in the text of the version the diagnostics were set for.
    pub range: Range<usize>,
    /// Seriousness, which picks the underline color.
    pub severity: Severity,
    /// Message shown on hover.
    pub message: String,
    /// Tool that reported it, such as `rustc` or `clippy`.
    pub source: Option<String>,
}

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

/// How a range of lines differs from the last committed version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineChangeKind {
    /// New lines.
    Added,
    /// Changed lines.
    Modified,
    /// Lines were removed just above this row.
    Deleted,
}

/// One entry of the completion menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Text shown in the menu.
    pub label: String,
    /// Extra information shown beside the label, such as a signature.
    pub detail: Option<String>,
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
struct Snippet {
    stops: Vec<Range<usize>>,
    current: usize,
    /// Buffer version the stops refer to.
    version: u64,
}

struct CompletionMenu {
    items: Vec<Completion>,
    /// Indices into `items` that match the typed prefix, best first.
    visible: Vec<usize>,
    selected: usize,
    /// Start of the word being completed.
    start: usize,
    scroll: UniformListScrollHandle,
}

struct Hover {
    /// Text range the popup describes; moving off it closes the popup.
    range: Range<usize>,
    diagnostics: Vec<Diagnostic>,
    info: Option<SharedString>,
}

/// The signature of the call around the cursor.
struct Signature {
    /// Where the popup hangs from.
    offset: usize,
    label: SharedString,
    /// The parameter being typed, as a byte range of `label`.
    active: Option<Range<usize>>,
}

#[derive(Default)]
pub(crate) struct Features {
    diagnostics: Option<(u64, Vec<Diagnostic>)>,
    signature: Option<Signature>,
    /// Changed rows against version control, drawn in the gutter.
    pub(crate) line_changes: Vec<(Range<u32>, LineChangeKind)>,
    menu: Option<CompletionMenu>,
    hover: Option<Hover>,
    /// Offset the pending hover request was made for.
    hover_pending: Option<usize>,
    hover_over_popup: bool,
    hover_timer: Option<Task<()>>,
    snippet: Option<Snippet>,
}

impl Features {
    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Diagnostics moved through the edits made since they were reported.
    fn current(&self, buffer: &Buffer) -> Vec<Diagnostic> {
        let Some((version, diagnostics)) = &self.diagnostics else {
            return Vec::new();
        };
        if *version == buffer.version() {
            return diagnostics.clone();
        }
        let Some(changes) = buffer.changes_since(*version) else {
            return Vec::new();
        };
        diagnostics
            .iter()
            .map(|diagnostic| {
                let start = map_forward(diagnostic.range.start, &changes);
                let end = map_forward(diagnostic.range.end, &changes).max(start);
                Diagnostic {
                    range: start..end,
                    ..diagnostic.clone()
                }
            })
            .collect()
    }
}

/// Underline color of each severity.
pub(crate) fn severity_color(severity: Severity, cx: &Context<EditorView>) -> Hsla {
    let colors = &cx.vireo_theme().colors;
    color(match severity {
        Severity::Error => colors.error,
        Severity::Warning => colors.warning,
        Severity::Information | Severity::Hint => colors.info,
    })
    .into()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Byte range of the word around `offset`, empty when there is none.
pub(crate) fn word_at(buffer: &Buffer, offset: usize) -> Range<usize> {
    let rope = buffer.rope();
    let offset = offset.min(rope.len_bytes());
    let char_index = rope.byte_to_char(offset);
    let mut start = char_index;
    while start > 0 && is_word_char(rope.char(start - 1)) {
        start -= 1;
    }
    let mut end = char_index;
    while end < rope.len_chars() && is_word_char(rope.char(end)) {
        end += 1;
    }
    rope.char_to_byte(start)..rope.char_to_byte(end)
}

/// Indices of `items` matching `typed`: prefix matches first, then
/// subsequence matches, each keeping the provider's order.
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
    // ---- diagnostics ----

    /// Replaces the diagnostics. Ranges refer to the text at buffer
    /// `version`; later edits move them along.
    pub fn set_diagnostics(
        &mut self,
        version: u64,
        mut diagnostics: Vec<Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        diagnostics.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.severity));
        self.features.diagnostics = Some((version, diagnostics));
        cx.notify();
    }

    /// Replaces the version control markers drawn in the gutter. Rows are
    /// rows of the current text.
    pub fn set_line_changes(
        &mut self,
        changes: Vec<(Range<u32>, LineChangeKind)>,
        cx: &mut Context<Self>,
    ) {
        if self.features.line_changes != changes {
            self.features.line_changes = changes;
            cx.notify();
        }
    }

    /// Underline segments of the visible diagnostics as `(row, column
    /// range, severity)`, most serious painted last.
    pub(crate) fn diagnostic_underlines(
        &self,
        rows: &Range<usize>,
    ) -> Vec<(usize, Range<usize>, Severity)> {
        let buffer = self.editor().buffer();
        let mut out = Vec::new();
        let mut diagnostics = self.features.current(buffer);
        diagnostics.sort_by_key(|diagnostic| std::cmp::Reverse(diagnostic.severity));
        for diagnostic in diagnostics {
            let from = buffer.offset_to_point(diagnostic.range.start);
            let to = buffer.offset_to_point(diagnostic.range.end);
            for row in from.row.max(rows.start)..=to.row.min(rows.end.saturating_sub(1)) {
                let start = if row == from.row { from.column } else { 0 };
                let mut end = if row == to.row {
                    to.column
                } else {
                    buffer.line_len(row)
                };
                // An empty range still deserves a mark: widen it to the
                // character it sits on.
                if start == end {
                    end = (start + 1).min(buffer.line_len(row).max(start + 1));
                }
                out.push((row, start..end, diagnostic.severity));
            }
        }
        out
    }

    // ---- completion ----

    /// Asks for completions at the newest cursor.
    pub(crate) fn request_completions(&mut self, trigger: Option<char>, cx: &mut Context<Self>) {
        let offset = self.editor().selections().newest().head;
        cx.emit(EditorEvent::CompletionRequested { offset, trigger });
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
            });
            self.refilter();
        }
        cx.notify();
    }

    /// Shows the signature of the call around the cursor, with the active
    /// parameter as a byte range of `label`; an empty label hides it.
    pub fn show_signature(
        &mut self,
        offset: usize,
        label: String,
        active: Option<Range<usize>>,
        cx: &mut Context<Self>,
    ) {
        self.features.signature = (!label.is_empty()).then(|| Signature {
            offset,
            active: active.filter(|range| range.end <= label.len()),
            label: label.into(),
        });
        cx.notify();
    }

    /// Closes the completion menu and the hover popup.
    pub fn dismiss_popups(&mut self, cx: &mut Context<Self>) {
        let had = self.features.menu.take().is_some()
            | self.features.hover.take().is_some()
            | self.features.signature.take().is_some();
        self.features.hover_pending = None;
        self.features.hover_timer = None;
        if had {
            cx.notify();
        }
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
            menu.selected = 0;
            menu.scroll.scroll_to_item(0, ScrollStrategy::Top);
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

    /// Drops the signature once the cursor left the line it was shown for.
    pub(crate) fn follow_signature(&mut self) {
        let Some(signature) = &self.features.signature else {
            return;
        };
        let buffer = self.editor().buffer();
        let head = self.editor().selections().newest().head;
        if head < signature.offset.saturating_sub(1)
            || buffer.offset_to_point(head).row != buffer.offset_to_point(signature.offset).row
        {
            self.features.signature = None;
        }
    }

    pub(crate) fn clear_hover(&mut self) {
        self.features.hover = None;
        self.features.hover_pending = None;
        self.features.hover_timer = None;
    }

    /// Reacts to text typed at a single cursor: narrows an open menu or
    /// asks for completions at the start of a word or after punctuation.
    pub(crate) fn typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.features.hover = None;
        let mut chars = text.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            self.features.menu = None;
            return;
        };
        if self.editor().selections().len() != 1 || self.marked.is_some() {
            return;
        }
        match c {
            '(' | ',' => {
                let offset = self.editor().selections().newest().head;
                cx.emit(EditorEvent::SignatureHelpRequested { offset });
            }
            ')' => self.features.signature = None,
            _ => {}
        }
        if is_word_char(c) {
            if self.features.menu.is_some() {
                self.refilter();
                return;
            }
            let head = self.editor().selections().newest().head;
            let word = word_at(self.editor().buffer(), head);
            if word.end - word.start == c.len_utf8() {
                self.request_completions(None, cx);
            }
        } else {
            self.features.menu = None;
            if !c.is_whitespace() {
                self.request_completions(Some(c), cx);
            }
        }
    }

    /// Moves the menu selection by `delta` rows, wrapping around.
    pub(crate) fn move_completion(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu) = self.features.menu.as_mut() else {
            return;
        };
        let len = menu.visible.len().cast_signed();
        menu.selected = (menu.selected.cast_signed() + delta)
            .rem_euclid(len)
            .cast_unsigned();
        menu.scroll
            .scroll_to_item(menu.selected, ScrollStrategy::Nearest);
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

    // ---- hover ----

    /// Starts or cancels the hover delay for the pointer at `position`.
    pub(crate) fn hover_moved(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.hover_target(position, window);
        if let Some(hover) = &self.features.hover {
            let inside = target.as_ref().is_some_and(|range| {
                range.start < hover.range.end && hover.range.start < range.end
            });
            if inside || self.features.hover_over_popup {
                return;
            }
            self.features.hover = None;
            cx.notify();
        }
        let Some(range) = target else {
            self.features.hover_timer = None;
            self.features.hover_pending = None;
            return;
        };
        if self.features.hover_pending == Some(range.start) {
            return;
        }
        self.features.hover_pending = Some(range.start);
        self.features.hover_timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(HOVER_DELAY).await;
            let _ = this.update(cx, |this, cx| this.open_hover(range, cx));
        }));
    }

    /// The word or diagnostic under the pointer, if the pointer is over text.
    fn hover_target(&mut self, position: Point<Pixels>, window: &Window) -> Option<Range<usize>> {
        let offset = self.offset_for_position(position, window)?;
        let buffer = self.editor().buffer();
        let diagnostic = self
            .features
            .current(buffer)
            .into_iter()
            .find(|diagnostic| diagnostic.range.start <= offset && offset < diagnostic.range.end)
            .map(|diagnostic| diagnostic.range);
        let word = word_at(buffer, offset);
        let range = diagnostic.or((!word.is_empty()).then_some(word))?;
        // The offset under the pointer is the nearest one, even past the
        // end of a line; only a pointer actually over the range counts.
        let left = self.position_of(range.start, window)?;
        let right = self.position_of(range.end, window)?;
        let on_row = (left.y..=left.y + px(self.layout?.line_height)).contains(&position.y)
            || left.y != right.y;
        (on_row && position.x >= left.x && (position.x <= right.x || left.y != right.y))
            .then_some(range)
    }

    fn open_hover(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let buffer = self.editor().buffer();
        let diagnostics: Vec<Diagnostic> = self
            .features
            .current(buffer)
            .into_iter()
            .filter(|diagnostic| {
                diagnostic.range.start < range.end.max(range.start + 1)
                    && range.start < diagnostic.range.end.max(diagnostic.range.start + 1)
            })
            .collect();
        self.features.hover = Some(Hover {
            range: range.clone(),
            diagnostics,
            info: None,
        });
        cx.emit(EditorEvent::HoverRequested {
            offset: range.start,
        });
        cx.notify();
    }

    /// Shows `text` (Markdown) for the hover requested at `offset`. Late
    /// answers for a word the pointer already left are dropped.
    pub fn show_hover(&mut self, offset: usize, text: String, cx: &mut Context<Self>) {
        if let Some(hover) = self.features.hover.as_mut()
            && hover.range.start <= offset
            && offset <= hover.range.end
            && !text.trim().is_empty()
        {
            hover.info = Some(SharedString::from(text));
            cx.notify();
        }
    }

    pub(crate) fn hover_left(&mut self, cx: &mut Context<Self>) {
        if !self.features.hover_over_popup && self.features.hover.take().is_some() {
            cx.notify();
        }
        self.features.hover_pending = None;
        self.features.hover_timer = None;
    }

    // ---- rendering ----

    /// The completion menu and the hover popup, drawn above everything.
    pub(crate) fn render_popups(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut popups = Vec::new();
        if let Some(start) = self.features.menu.as_ref().map(|menu| menu.start)
            && let Some(origin) = self.position_of(start, window)
            && let Some(layout) = self.layout
        {
            // Below the line when the menu fits there, otherwise above it:
            // the menu must never cover what is being typed.
            let height = px(self.menu_height());
            let below = origin.y + px(layout.line_height) + px(2.0);
            let room_below = window.viewport_size().height - below - px(8.0);
            let y = if height > room_below && origin.y - height - px(2.0) > px(8.0) {
                origin.y - height - px(2.0)
            } else {
                below
            };
            popups.push(self.render_menu(point(origin.x - px(8.0), y), cx));
        }
        if let Some(offset) = self
            .features
            .signature
            .as_ref()
            .map(|signature| signature.offset)
            && self.features.menu.is_none()
            && let Some(origin) = self.position_of(offset, window)
        {
            popups.push(self.render_signature(origin, cx));
        }
        if let Some(start) = self.features.hover.as_ref().map(|hover| hover.range.start)
            && self
                .features
                .hover
                .as_ref()
                .is_some_and(|hover| hover.info.is_some() || !hover.diagnostics.is_empty())
            && let Some(origin) = self.position_of(start, window)
        {
            popups.push(self.render_hover(origin, cx));
        }
        popups
    }

    /// Height of the completion menu for its current items.
    fn menu_height(&self) -> f32 {
        let rows = self
            .features
            .menu
            .as_ref()
            .map_or(0, |menu| menu.visible.len().min(MENU_ROWS));
        #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
        let rows = rows as f32;
        rows * MENU_ROW_HEIGHT + 8.0
    }

    fn render_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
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
                        Some(
                            div()
                                .id(("completion", row))
                                .h(px(MENU_ROW_HEIGHT))
                                .mx_1()
                                .px_2()
                                .flex()
                                .items_center()
                                .gap_3()
                                .rounded(px(3.0))
                                .cursor_pointer()
                                .when(selected, |el| el.bg(theme.list_active))
                                .child(
                                    div()
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_color(label_color)
                                        .child(item.label.clone()),
                                )
                                .when_some(
                                    item.detail.clone().filter(|detail| *detail != item.label),
                                    |el, detail| {
                                        el.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .text_right()
                                                .text_size(px(12.0))
                                                .text_color(theme.muted_foreground)
                                                .child(detail),
                                        )
                                    },
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if let Some(menu) = this.features.menu.as_mut() {
                                        menu.selected = row;
                                    }
                                    this.accept_completion(window, cx);
                                })),
                        )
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

    fn render_signature(&mut self, origin: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(signature) = self.features.signature.as_ref() else {
            return div().into_any_element();
        };
        let highlights = signature
            .active
            .clone()
            .map(|range| {
                vec![(
                    range,
                    HighlightStyle {
                        color: Some(theme.primary),
                        font_weight: Some(FontWeight::BOLD),
                        ..HighlightStyle::default()
                    },
                )]
            })
            .unwrap_or_default();
        let mono = cx.theme().mono_font_family.clone();
        deferred(
            anchored()
                .position(origin)
                .offset(point(px(-8.0), px(-34.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("signature-help")
                        .occlude()
                        .max_w(px(POPUP_MAX_WIDTH))
                        .px_2()
                        .py_1()
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(6.0))
                        .shadow_md()
                        .font(font(mono))
                        .text_size(px(12.5))
                        .child(
                            StyledText::new(signature.label.clone()).with_highlights(highlights),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn render_hover(&mut self, origin: Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(hover) = self.features.hover.as_ref() else {
            return div().into_any_element();
        };
        let mut sections: Vec<AnyElement> = Vec::new();
        for diagnostic in &hover.diagnostics {
            let tone = severity_color(diagnostic.severity, cx);
            let source = diagnostic.source.clone();
            sections.push(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_none().w(px(3.0)).rounded(px(1.5)).bg(tone))
                    .child(div().flex_1().child(diagnostic.message.clone()).when_some(
                        source,
                        |el, source| {
                            el.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme.muted_foreground)
                                    .child(source),
                            )
                        },
                    ))
                    .into_any_element(),
            );
        }
        if let Some(info) = hover.info.clone() {
            if !sections.is_empty() {
                sections.push(div().h(px(1.0)).bg(theme.border).into_any_element());
            }
            sections.extend(render_markdown(&info, cx));
        }

        let line_height = self.layout.map_or(20.0, |layout| layout.line_height);
        // Below the hovered line, or above it when the window ends first.
        let line = Bounds::new(origin, size(px(1.0), px(line_height)));
        deferred(
            anchored()
                .attach(line, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .offset(point(px(-8.0), px(2.0)))
                .snap_to_window_with_margin(px(8.0))
                .child(
                    div()
                        .id("hover-popup")
                        .occlude()
                        .max_w(px(POPUP_MAX_WIDTH))
                        .max_h(px(POPUP_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .p_2()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(6.0))
                        .shadow_lg()
                        .text_size(px(13.0))
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            this.features.hover_over_popup = *hovered;
                            if !*hovered {
                                this.hover_left(cx);
                            }
                        }))
                        .children(sections),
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

/// A small Markdown renderer for hover text: paragraphs, and fenced code
/// blocks highlighted with the editor's languages. Inline markers are
/// dropped rather than styled.
fn render_markdown(text: &str, cx: &Context<EditorView>) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    let mut out = Vec::new();
    let mut paragraph = String::new();
    let mut code: Option<(String, String)> = None;

    let flush = |paragraph: &mut String, out: &mut Vec<AnyElement>| {
        let text = paragraph.trim();
        if !text.is_empty() {
            out.push(div().child(styled_prose(text, cx)).into_any_element());
        }
        paragraph.clear();
    };

    for line in text.lines() {
        if let Some((language, body)) = code.as_mut() {
            if line.trim_start().starts_with("```") {
                out.push(render_code(language, body.trim_end_matches('\n'), cx));
                code = None;
            } else {
                body.push_str(line);
                body.push('\n');
            }
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(info) = trimmed.strip_prefix("```") {
            flush(&mut paragraph, &mut out);
            code = Some((info.trim().to_owned(), String::new()));
        } else if trimmed.is_empty() {
            flush(&mut paragraph, &mut out);
        } else if trimmed.chars().all(|c| c == '-' || c == '_' || c == '*') && trimmed.len() >= 3 {
            flush(&mut paragraph, &mut out);
            out.push(div().h(px(1.0)).bg(theme.border).into_any_element());
        } else if let Some(item) = list_item(trimmed) {
            flush(&mut paragraph, &mut out);
            out.push(
                div()
                    .flex()
                    .gap_1p5()
                    .pl_1()
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.muted_foreground)
                            .child("\u{2022}"),
                    )
                    .child(div().flex_1().min_w_0().child(styled_prose(item, cx)))
                    .into_any_element(),
            );
        } else if let Some(heading) = trimmed.strip_prefix('#') {
            flush(&mut paragraph, &mut out);
            let heading = heading.trim_start_matches('#').trim();
            out.push(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(styled_prose(heading, cx))
                    .into_any_element(),
            );
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
        }
    }
    if let Some((language, body)) = code {
        out.push(render_code(&language, body.trim_end_matches('\n'), cx));
    }
    flush(&mut paragraph, &mut out);
    out
}

/// The text of a list item line (`- `, `* `, `+ ` or `1. `).
fn list_item(line: &str) -> Option<&str> {
    if let Some(rest) = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("+ "))
    {
        return Some(rest);
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0)
        .then(|| line[digits..].strip_prefix(". "))
        .flatten()
}

/// How a piece of inline Markdown is shown: a set of the flags below.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Inline(u8);

impl Inline {
    const CODE: u8 = 1;
    const BOLD: u8 = 2;
    const ITALIC: u8 = 4;
    const LINK: u8 = 8;

    fn has(self, flag: u8) -> bool {
        self.0 & flag != 0
    }

    fn with(self, flag: u8) -> Self {
        Self(self.0 | flag)
    }

    fn toggle(&mut self, flag: u8) {
        self.0 ^= flag;
    }
}

type Styles = Vec<(Range<usize>, Inline)>;

fn push_styled(out: &mut String, styles: &mut Styles, piece: &str, style: Inline) {
    let start = out.len();
    out.push_str(piece);
    if style != Inline::default() && !piece.is_empty() {
        styles.push((start..out.len(), style));
    }
}

/// Plain text of inline Markdown with the style of each byte range: the
/// markers go, link text stays without its target, escapes are resolved.
/// Markers without a partner are kept as text.
fn parse_inline(text: &str) -> (String, Styles) {
    let mut out = String::with_capacity(text.len());
    let mut styles = Styles::new();
    let mut current = Inline::default();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = match c {
            '\\' if after.starts_with(|n: char| n.is_ascii_punctuation()) => {
                let next = after.chars().next().map_or(0, char::len_utf8);
                push_styled(&mut out, &mut styles, &after[..next], current);
                &after[next..]
            }
            '`' => {
                let ticks = rest.bytes().take_while(|b| *b == b'`').count();
                let fence = &rest[..ticks];
                if let Some(end) = rest[ticks..].find(fence) {
                    let code = rest[ticks..ticks + end].trim();
                    push_styled(&mut out, &mut styles, code, current.with(Inline::CODE));
                    &rest[ticks + end + ticks..]
                } else {
                    push_styled(&mut out, &mut styles, fence, current);
                    &rest[ticks..]
                }
            }
            '[' => {
                if let Some((label, used)) = link(rest) {
                    push_link(&mut out, &mut styles, label, current);
                    &rest[used..]
                } else {
                    push_styled(&mut out, &mut styles, "[", current);
                    after
                }
            }
            '*' | '_' => {
                let run = rest.bytes().take_while(|b| *b == c as u8).count().min(2);
                let marker = &rest[..run];
                let flag = if run == 2 {
                    Inline::BOLD
                } else {
                    Inline::ITALIC
                };
                let word_inside = c == '_'
                    && out.ends_with(|p: char| p.is_alphanumeric())
                    && rest[run..].starts_with(|n: char| n.is_alphanumeric());
                let unpaired = !current.has(flag) && !rest[run..].contains(marker);
                if word_inside || unpaired {
                    push_styled(&mut out, &mut styles, marker, current);
                } else {
                    current.toggle(flag);
                }
                &rest[run..]
            }
            _ => {
                let len = rest
                    .find(['\\', '`', '[', '*', '_'])
                    .filter(|at| *at > 0)
                    .unwrap_or(c.len_utf8());
                push_styled(&mut out, &mut styles, &rest[..len], current);
                &rest[len..]
            }
        };
    }
    (out, styles)
}

/// Appends a link label in link style, keeping its own code or emphasis.
fn push_link(out: &mut String, styles: &mut Styles, label: &str, current: Inline) {
    let (inner, inner_styles) = parse_inline(label);
    let base = out.len();
    out.push_str(&inner);
    let mut cuts = vec![0, inner.len()];
    for (range, _) in &inner_styles {
        cuts.extend([range.start, range.end]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    for pair in cuts.windows(2) {
        let own = inner_styles
            .iter()
            .find(|(range, _)| range.contains(&pair[0]))
            .map_or(0, |(_, style)| style.0);
        let style = Inline(current.0 | own).with(Inline::LINK);
        styles.push((base + pair[0]..base + pair[1], style));
    }
}

/// A `[label](target)` link, or a `[label]` reference written with code
/// inside, at the start of `text`: its label and the bytes it spans.
fn link(text: &str) -> Option<(&str, usize)> {
    let mut depth = 0;
    let close = text.char_indices().find_map(|(at, c)| {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
        None
    })?;
    let label = &text[1..close];
    let after = &text[close + 1..];
    if let Some(target) = after.strip_prefix('(') {
        let end = target.find(')')?;
        return Some((label, close + 2 + end + 1));
    }
    // Rustdoc intra-doc links such as [`Vec`] that the server left as is.
    (label.starts_with('`') && label.ends_with('`')).then_some((label, close + 1))
}

/// A paragraph of hover text with its inline Markdown styled.
fn styled_prose(text: &str, cx: &App) -> StyledText {
    let theme = cx.theme();
    let link = theme.link;
    let code_background = theme.muted;
    let (plain, styles) = parse_inline(text);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = styles
        .into_iter()
        .map(|(range, inline)| {
            let mut style = HighlightStyle::default();
            if inline.has(Inline::CODE) {
                style.background_color = Some(code_background);
            }
            if inline.has(Inline::BOLD) {
                style.font_weight = Some(FontWeight::SEMIBOLD);
            }
            if inline.has(Inline::ITALIC) {
                style.font_style = Some(FontStyle::Italic);
            }
            if inline.has(Inline::LINK) {
                style.color = Some(link);
            }
            (range, style)
        })
        .collect();
    StyledText::new(plain).with_highlights(highlights)
}

/// Syntax highlights for a code snippet in `language` (a name or a common
/// short form such as `rs` or `py`), styled with the active theme. Empty
/// for unknown languages.
pub fn code_highlights(
    language: &str,
    code: &str,
    cx: &App,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let theme = cx.vireo_theme().clone();
    let registry = &cx.global::<Languages>().0;
    let name = match language {
        "rs" => "rust",
        "ts" => "typescript",
        "js" => "javascript",
        "py" => "python",
        "sh" | "shell" | "zsh" => "bash",
        "yml" => "yaml",
        "md" => "markdown",
        "c++" | "cc" | "hpp" => "cpp",
        other => other,
    };
    registry
        .by_name(name)
        .and_then(|language| {
            let rope = ropey::Rope::from_str(code);
            let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false))?;
            Some(
                syntax
                    .highlights(&rope, 0..code.len())
                    .into_iter()
                    .filter_map(|span| {
                        let style = theme.syntax.get(span.highlight.theme_key())?;
                        Some((
                            span.range,
                            HighlightStyle {
                                color: style.color.map(|value| color(value).into()),
                                font_style: style.italic.then_some(FontStyle::Italic),
                                font_weight: style.bold.then_some(FontWeight::BOLD),
                                ..HighlightStyle::default()
                            },
                        ))
                    })
                    .collect(),
            )
        })
        .unwrap_or_default()
}

fn render_code(language: &str, code: &str, cx: &Context<EditorView>) -> AnyElement {
    let theme = cx.vireo_theme().clone();
    let highlights = code_highlights(language, code, cx);
    let mono = cx.theme().mono_font_family.clone();
    div()
        .font(font(mono))
        .text_size(px(12.5))
        .text_color(color(theme.colors.editor_foreground))
        .child(StyledText::new(SharedString::from(code.to_owned())).with_highlights(highlights))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: None,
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

    #[test]
    fn words_stop_at_punctuation() {
        let mut buffer = Buffer::default();
        buffer
            .edit([vireo_editor_core::Edit {
                range: 0..0,
                text: "self.value_1 + é".to_owned(),
            }])
            .expect("valid");
        assert_eq!(word_at(&buffer, 7), 5..12);
        assert_eq!(word_at(&buffer, 12), 5..12);
        assert_eq!(word_at(&buffer, 13), 13..13);
        assert_eq!(word_at(&buffer, buffer.len()), 15..17);
    }

    fn plain(text: &str) -> String {
        parse_inline(text).0
    }

    #[test]
    fn inline_markers_are_dropped() {
        assert_eq!(plain("**bold** and `code`"), "bold and code");
        assert_eq!(plain(r"a \* b"), "a * b");
        assert_eq!(plain("snake_case_name"), "snake_case_name");
        assert_eq!(plain("2 * 3"), "2 * 3");
    }

    #[test]
    fn links_keep_their_text_and_style() {
        let (text, styles) =
            parse_inline("calls [snapshot](https://docs.rs/x#method.snapshot) once");
        assert_eq!(text, "calls snapshot once");
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].0, 6..14);
        assert!(styles[0].1.has(Inline::LINK));

        let (text, styles) = parse_inline("see [`Vec`] and `len`");
        assert_eq!(text, "see Vec and len");
        assert!(styles[0].1.has(Inline::LINK) && styles[0].1.has(Inline::CODE));
        assert_eq!(styles[1], (12..15, Inline(Inline::CODE)));
    }

    #[test]
    fn list_items_and_their_markers() {
        assert_eq!(list_item("- one"), Some("one"));
        assert_eq!(list_item("12. twelve"), Some("twelve"));
        assert_eq!(list_item("-not"), None);
        assert_eq!(list_item("2024 was"), None);
    }
}
