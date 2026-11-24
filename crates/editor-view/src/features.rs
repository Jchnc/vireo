//! Language features shown in the editor: diagnostics, completion and hover.
//!
//! The view knows nothing about where these come from. It asks through
//! [`EditorEvent`]s and is answered through plain methods, so a language
//! server, a linter or a test can drive it alike.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use vireo_editor_core::{Buffer, TextChange};
use vireo_language::Syntax;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, UniformListScrollHandle, Window,
    anchored, deferred, div, font, point, px, uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::tip::Tipped;
use vireo_ui::{ActiveVireoTheme as _, color};

use crate::completion_tip::completion_tip;
use crate::hover::HoverState;
use crate::rows::Visible;
use crate::syntax::{Languages, map_forward};
use crate::view::{EditorEvent, EditorView};

const MENU_ROWS: usize = 10;
const MENU_ROW_HEIGHT: f32 = 24.0;
const MENU_WIDTH: f32 = 420.0;
const POPUP_MAX_WIDTH: f32 = 560.0;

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
    /// The tool's code for it, such as `E0308`.
    pub code: Option<String>,
    /// Page that explains the code, opened from the popup.
    pub code_url: Option<String>,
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
    /// What the entry does, in plain text, shown with the whole signature in a
    /// tip when the pointer rests on the entry.
    pub documentation: Option<String>,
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

/// The signature of the call around the cursor.
struct Signature {
    /// Where the popup hangs from.
    offset: usize,
    label: SharedString,
    /// The parameter being typed, as a byte range of `label`.
    active: Option<Range<usize>>,
}

/// What [`Features::current`] answered last.
struct Cached {
    /// The buffer version and the generation it was worked out for.
    key: (u64, u64),
    items: Rc<[Diagnostic]>,
}

/// The diagnostics one origin reported, for the text of one version.
#[derive(Clone)]
pub(crate) struct DiagnosticSet {
    origin: String,
    version: u64,
    items: Vec<Diagnostic>,
}

#[derive(Default)]
pub(crate) struct Features {
    /// One set per origin, so that what a language server reports and what
    /// a build reports do not replace each other.
    diagnostics: Vec<DiagnosticSet>,
    /// Bumped whenever a set changes, which outdates `cache`.
    generation: u64,
    /// The answer of `current` for a buffer version and generation.
    cache: RefCell<Option<Cached>>,
    signature: Option<Signature>,
    menu: Option<CompletionMenu>,
    pub(crate) hover: HoverState,
    snippet: Option<Snippet>,
}

impl Features {
    /// What every origin reported, for another view of the document.
    pub(crate) fn diagnostic_sets(&self) -> Vec<DiagnosticSet> {
        self.diagnostics.clone()
    }

    pub(crate) fn set_diagnostic_sets(&mut self, sets: Vec<DiagnosticSet>) {
        self.diagnostics = sets;
        self.generation += 1;
    }

    pub(crate) fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Replaces what `origin` reported; an empty list takes its set away.
    pub(crate) fn set_diagnostics(
        &mut self,
        origin: &str,
        version: u64,
        mut items: Vec<Diagnostic>,
    ) {
        items.sort_by_key(|diagnostic| (diagnostic.range.start, diagnostic.severity));
        self.generation += 1;
        let position = self.diagnostics.iter().position(|set| set.origin == origin);
        match (position, items.is_empty()) {
            (Some(index), true) => {
                self.diagnostics.remove(index);
            }
            (Some(index), false) => {
                self.diagnostics[index] = DiagnosticSet {
                    origin: origin.to_owned(),
                    version,
                    items,
                };
            }
            (None, true) => {}
            (None, false) => self.diagnostics.push(DiagnosticSet {
                origin: origin.to_owned(),
                version,
                items,
            }),
        }
    }

    /// Every origin's diagnostics, moved through the edits made since they
    /// were reported. Frames that follow each other share the answer.
    pub(crate) fn current(&self, buffer: &Buffer) -> Rc<[Diagnostic]> {
        let key = (buffer.version(), self.generation);
        if let Some(cached) = &*self.cache.borrow()
            && cached.key == key
        {
            return Rc::clone(&cached.items);
        }
        let items: Rc<[Diagnostic]> = self
            .diagnostics
            .iter()
            .flat_map(|set| moved_through_edits(set, buffer))
            .collect();
        *self.cache.borrow_mut() = Some(Cached {
            key,
            items: Rc::clone(&items),
        });
        items
    }
}

/// The diagnostics of `set` at the text of `buffer` now.
fn moved_through_edits(set: &DiagnosticSet, buffer: &Buffer) -> Vec<Diagnostic> {
    if set.version == buffer.version() {
        return set.items.clone();
    }
    let Some(changes) = buffer.changes_since(set.version) else {
        return Vec::new();
    };
    set.items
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

    /// Replaces the diagnostics a language server reported. Ranges refer
    /// to the text at buffer `version`; later edits move them along.
    pub fn set_diagnostics(
        &mut self,
        version: u64,
        diagnostics: Vec<Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        self.set_diagnostics_from("", version, diagnostics, cx);
    }

    /// Replaces the diagnostics `origin` reported, such as a build, and
    /// leaves those of other origins as they are. `set_diagnostics` is the
    /// origin named by an empty string.
    pub fn set_diagnostics_from(
        &mut self,
        origin: &str,
        version: u64,
        diagnostics: Vec<Diagnostic>,
        cx: &mut Context<Self>,
    ) {
        self.tell_peers(cx, {
            let (origin, diagnostics) = (origin.to_owned(), diagnostics.clone());
            move |peer, cx| {
                peer.features
                    .set_diagnostics(&origin, version, diagnostics.clone());
                cx.notify();
            }
        });
        self.features.set_diagnostics(origin, version, diagnostics);
        cx.notify();
    }

    /// Underline segments of the visible diagnostics as `(row, column
    /// range, severity)`, most serious painted last.
    pub(crate) fn diagnostic_underlines(
        &self,
        rows: &Visible,
    ) -> Vec<(usize, Range<usize>, Severity)> {
        let buffer = self.editor.buffer();
        let mut out = Vec::new();
        let current = self.features.current(&buffer);
        let mut diagnostics: Vec<&Diagnostic> = current.iter().collect();
        diagnostics.sort_by_key(|diagnostic| std::cmp::Reverse(diagnostic.severity));
        for diagnostic in diagnostics {
            let from = buffer.offset_to_point(diagnostic.range.start);
            let to = buffer.offset_to_point(diagnostic.range.end);
            for (_, row) in rows.within(from.row..=to.row) {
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
            | self.features.hover.dismiss()
            | self.features.signature.take().is_some()
            | self.dismiss_blame_card();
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
        let typed = self.editor.buffer().slice(start..head).to_string();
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
        let word = word_at(&self.editor.buffer(), head);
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
        let buffer = self.editor.buffer();
        let head = self.editor().selections().newest().head;
        if head < signature.offset.saturating_sub(1)
            || buffer.offset_to_point(head).row != buffer.offset_to_point(signature.offset).row
        {
            self.features.signature = None;
        }
    }

    /// Reacts to text typed at a single cursor: narrows an open menu or
    /// asks for completions at the start of a word or after punctuation.
    pub(crate) fn typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.clear_hover();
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
            let word = word_at(&self.editor.buffer(), head);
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
        let end = word_at(&self.editor.buffer(), head).end.max(head);
        // Lines after the first line up with the line the text goes into.
        let (insert_text, tab_stops) = {
            let editor = self.editor();
            let buffer = editor.buffer();
            let rope = buffer.rope();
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
                version: self.editor.buffer().version(),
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
        let buffer = self.editor.buffer();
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
        if self.features.hover.shown().is_some()
            && let Some(origin) = self.hover_origin(window)
        {
            popups.push(self.render_hover(origin, cx));
        }
        self.sync_hover_focus(window, cx);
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
                        let tip = completion_tip(item);
                        let row_element = ListRow::new(("completion", row))
                            .mx_1()
                            .selected(selected)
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
                        Some(match tip {
                            // The row cuts the text off or never had room for it.
                            Some(tip) => Tipped::new(
                                ("completion-tip", row),
                                tip,
                                div()
                                    .id(("completion-row", row))
                                    .relative()
                                    .child(row_element),
                            )
                            .into_any_element(),
                            None => row_element.into_any_element(),
                        })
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

    fn diagnostic(range: Range<usize>, message: &str) -> Diagnostic {
        Diagnostic {
            range,
            severity: Severity::Error,
            message: message.to_owned(),
            source: None,
            code: None,
            code_url: None,
        }
    }

    fn messages(features: &Features, buffer: &Buffer) -> Vec<String> {
        let mut messages: Vec<String> = features
            .current(buffer)
            .iter()
            .map(|diagnostic| diagnostic.message.clone())
            .collect();
        messages.sort();
        messages
    }

    #[test]
    fn origins_keep_their_own_diagnostics() {
        let buffer = Buffer::new("let a = 1;\nlet b = 2;\n");
        let version = buffer.version();
        let mut features = Features::default();

        features.set_diagnostics("", version, vec![diagnostic(0..3, "server")]);
        features.set_diagnostics("build", version, vec![diagnostic(11..14, "build")]);
        assert_eq!(messages(&features, &buffer), ["build", "server"]);

        features.set_diagnostics("build", version, vec![diagnostic(4..5, "build again")]);
        assert_eq!(messages(&features, &buffer), ["build again", "server"]);

        features.set_diagnostics("", version, Vec::new());
        assert_eq!(messages(&features, &buffer), ["build again"]);

        features.set_diagnostics("build", version, Vec::new());
        assert_eq!(messages(&features, &buffer), Vec::<String>::new());
    }

    #[test]
    fn each_origin_follows_the_edits_made_since_its_own_version() {
        let mut buffer = Buffer::new("let a = 1;\nlet b = 2;\n");
        let before = buffer.version();
        let mut features = Features::default();
        features.set_diagnostics("build", before, vec![diagnostic(15..16, "b")]);
        buffer
            .edit([vireo_editor_core::Edit {
                range: 0..0,
                text: "// note
"
                .to_owned(),
            }])
            .expect("edit");
        features.set_diagnostics("", buffer.version(), vec![diagnostic(8 + 4..8 + 5, "a")]);

        let found = features.current(&buffer);

        let b = found.iter().find(|d| d.message == "b").expect("kept");
        assert_eq!(b.range, 23..24);
        let a = found.iter().find(|d| d.message == "a").expect("kept");
        assert_eq!(a.range, 12..13);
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
}
