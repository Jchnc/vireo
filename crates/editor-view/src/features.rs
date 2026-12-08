//! Language features shown in the editor: diagnostics, completion and hover.
//!
//! The view knows nothing about where these come from. It asks through
//! [`EditorEvent`]s and is answered through plain methods, so a language
//! server, a linter or a test can drive it alike.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use vireo_editor_core::{Buffer, Edit, Point as BufferPoint};
use vireo_language::Syntax;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, FontStyle, FontWeight, HighlightStyle, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Point, SharedString, Styled as _, StyledText, Window,
    anchored, div, font, point,
};
use vireo_ui::overlay::overlay;
use vireo_ui::surface::{Surface, popover};
use vireo_ui::{ActiveVireoTheme as _, color};

mod completion;

pub use self::completion::{
    CodeActionItem, Completion, CompletionDocs, CompletionKind, ResolvedCompletion,
};
use self::completion::{CompletionMenu, Snippet};
use crate::hover::HoverState;
use crate::occurrences::is_word_char;
use crate::rows::Visible;
use crate::syntax::{Languages, map_forward};
use crate::view::{EditorEvent, EditorView};
use vireo_ui::zoom::zoomed;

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
    /// What the tool added to the message.
    pub details: DiagnosticDetails,
}

/// What a tool says about a diagnostic beyond its message, shown on hover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticDetails {
    /// Other places the diagnostic points at, with what it says of each.
    pub related: Vec<RelatedPlace>,
    /// Remarks and hints, each as written: `help: consider borrowing here`.
    pub notes: Vec<String>,
    /// Changes that put the problem right.
    pub fixes: Vec<Fix>,
}

/// A place a diagnostic points at besides its own range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedPlace {
    /// What the tool says of the place, such as `value moved here`.
    pub message: String,
    /// Where it is, as people read it: `src/main.rs:10:16`.
    pub place: String,
    /// The link that opens the place, in the form editor links take.
    pub target: String,
}

/// A change to the text that a tool suggests as the answer to a diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    /// What the change does, such as `Use is_empty`.
    pub title: String,
    /// The replacements, as byte ranges of the text the diagnostics were set for.
    pub edits: Vec<Edit>,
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
    /// The characters besides `(` and `,` whose typing asks for the signature of a call.
    signature_triggers: Vec<char>,
    menu: Option<CompletionMenu>,
    pub(crate) hover: HoverState,
    snippet: Option<Snippet>,
    /// How abbreviations are offered and expanded.
    emmet: vireo_emmet::Config,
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

    /// Closes the menu.
    pub(crate) fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Whether the menu open is the list of code actions.
    pub(crate) fn choosing(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.choose)
    }

    /// Whether the signature of a call is on show.
    pub(crate) fn signature_open(&self) -> bool {
        self.signature.is_some()
    }

    /// Whether the menu open completes a whole token, such as a path.
    pub(crate) fn token_menu_open(&self) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.token)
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
            let mut moved = Diagnostic {
                range: start..end,
                ..diagnostic.clone()
            };
            for fix in &mut moved.details.fixes {
                for edit in &mut fix.edits {
                    let from = map_forward(edit.range.start, &changes);
                    let to = map_forward(edit.range.end, &changes).max(from);
                    edit.range = from..to;
                }
            }
            moved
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

/// Whether the `.` that follows `before`, the text of its line, is the point of a number such as
/// `1.`, `0x1F.` or `1_000.`, and not the access of a member: the word it follows starts with a
/// digit and is not itself a field after another `.`, as the `0` of `x.0.` is, which has members
/// of its own.
fn is_decimal_point(before: &str) -> bool {
    let rest = before.trim_end_matches(|c| is_word_char(c, &[]));
    let word = &before[rest.len()..];
    word.starts_with(|c: char| c.is_ascii_digit()) && !rest.ends_with('.')
}

/// Whether `typed`, the text from inside the parentheses of a call to the cursor, has gone
/// past the `)` that closes it: a `)` that nothing in it opened. Parentheses in a string do not
/// count.
fn left_call(typed: &str) -> bool {
    let mut open = 0_usize;
    let mut in_string = false;
    let mut escaped = false;
    for c in typed.chars() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '(' => open += 1,
            ')' => match open.checked_sub(1) {
                Some(rest) => open = rest,
                None => return true,
            },
            _ => {}
        }
    }
    false
}

/// Byte range of the word around `offset`, empty when there is none. `words` are the characters
/// besides letters, digits and `_` that the language counts as part of a word.
pub(crate) fn word_at(buffer: &Buffer, offset: usize, words: &[char]) -> Range<usize> {
    let rope = buffer.rope();
    let offset = offset.min(rope.len_bytes());
    let char_index = rope.byte_to_char(offset);
    let mut start = char_index;
    while start > 0 && is_word_char(rope.char(start - 1), words) {
        start -= 1;
    }
    let mut end = char_index;
    while end < rope.len_chars() && is_word_char(rope.char(end), words) {
        end += 1;
    }
    rope.char_to_byte(start)..rope.char_to_byte(end)
}

impl EditorView {
    /// Byte range of the word around `offset`, as the language of the file counts words.
    pub(crate) fn word_at(&self, offset: usize) -> Range<usize> {
        word_at(
            &self.editor().buffer(),
            offset,
            &self.editor().settings().typing.word_chars,
        )
    }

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

    /// The diagnostic to explain for the newest cursor: the one the cursor is in, or else one on
    /// its line, the most serious first.
    #[must_use]
    pub fn diagnostic_at_cursor(&self) -> Option<Diagnostic> {
        let buffer = self.editor.buffer();
        let head = self.editor.selections().newest().head;
        let row = buffer.offset_to_point(head).row;
        let line = buffer.point_to_offset(BufferPoint { row, column: 0 })
            ..buffer.point_to_offset(BufferPoint {
                row,
                column: buffer.line_len(row),
            });
        let current = self.features.current(&buffer);
        nearest_diagnostic(&current, head, &line).cloned()
    }

    /// The fixes the diagnostics on the lines `range` touches offer, the
    /// ones under `range` itself first.
    #[must_use]
    pub fn fixes_in(&self, range: &Range<usize>) -> Vec<Fix> {
        let buffer = self.editor.buffer();
        let line_of = |offset: usize| buffer.offset_to_point(offset).row;
        let rows = line_of(range.start)..=line_of(range.end);
        let current = self.features.current(&buffer);
        let mut touching: Vec<&Diagnostic> = current
            .iter()
            .filter(|diagnostic| {
                !diagnostic.details.fixes.is_empty()
                    && line_of(diagnostic.range.start) <= *rows.end()
                    && *rows.start() <= line_of(diagnostic.range.end)
            })
            .collect();
        touching.sort_by_key(|diagnostic| {
            let under = diagnostic.range.start <= range.end && range.start <= diagnostic.range.end;
            (!under, diagnostic.range.start)
        });
        touching
            .into_iter()
            .flat_map(|diagnostic| diagnostic.details.fixes.iter().cloned())
            .collect()
    }

    /// Makes the change `fix` describes, as one step to undo. Whether it
    /// fit the text.
    pub fn apply_fix(&mut self, fix: &Fix, window: &Window, cx: &mut Context<Self>) -> bool {
        self.apply_edits(fix.edits.clone(), window, cx)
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

    /// Sets the characters, besides `(` and `,`, whose typing asks for the signature of a call.
    pub fn set_signature_triggers(&mut self, triggers: Vec<char>) {
        self.features.signature_triggers = triggers;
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

    /// Drops the signature once the cursor left the call it was shown for: the line it was
    /// shown on, or the parentheses of the call.
    pub(crate) fn follow_signature(&mut self) {
        let Some(signature) = &self.features.signature else {
            return;
        };
        let buffer = self.editor.buffer();
        let head = self.editor().selections().newest().head;
        let gone = head < signature.offset.saturating_sub(1)
            || buffer.offset_to_point(head).row != buffer.offset_to_point(signature.offset).row
            || (signature.offset < head
                && left_call(&buffer.slice(signature.offset..head).to_string()));
        if gone {
            self.features.signature = None;
        }
    }

    /// Reacts to text typed at a single cursor: narrows an open menu or
    /// asks for completions at the start of a word or after punctuation.
    pub(crate) fn typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.clear_hover();
        // What is typed is not what the list of code actions was asked for.
        if self.features.choosing() {
            self.features.menu = None;
        }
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
            other if self.features.signature_triggers.contains(&other) => {
                let offset = self.editor().selections().newest().head;
                cx.emit(EditorEvent::SignatureHelpRequested { offset });
            }
            _ => {}
        }
        // The menu of a path stays through its punctuation and goes at a space; the edit asked
        // for its items again.
        if self.features.token_menu_open() {
            if c.is_whitespace() {
                self.features.menu = None;
            }
            return;
        }
        if is_word_char(c, &self.editor().settings().typing.word_chars) {
            if self.features.menu.is_some() {
                self.refilter();
                self.request_resolve(false, cx);
                return;
            }
            let head = self.editor().selections().newest().head;
            let word = self.word_at(head);
            if word.end - word.start == c.len_utf8() {
                self.request_completions(None, cx);
                self.offer_emmet(cx);
            }
        } else {
            self.features.menu = None;
            let decimal_point = c == '.' && self.after_number();
            if !c.is_whitespace() && !decimal_point {
                self.request_completions(Some(c), cx);
                self.offer_emmet(cx);
            }
        }
    }

    /// Whether the `.` just typed continues a number, which has no members worth asking for:
    /// the `1.` of `1.0`. Ctrl+Space still asks.
    fn after_number(&self) -> bool {
        let buffer = self.editor.buffer();
        let rope = buffer.rope();
        let dot = self.editor().selections().newest().head.saturating_sub(1);
        let line_start = rope.line_to_byte(rope.byte_to_line(dot));
        // A number is short; the start of a long line is not read.
        let from = rope.byte_to_char(dot).saturating_sub(64);
        let from = rope.char_to_byte(from).max(line_start);
        is_decimal_point(&buffer.slice(from..dot).to_string())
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
        {
            popups.extend(self.render_completion(origin, window, cx));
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
        let mono = self.code_font(cx);
        overlay(
            anchored()
                .position(origin)
                .offset(point(zoomed(-8.0), zoomed(-34.0)))
                .snap_to_window_with_margin(zoomed(8.0)),
            vireo_ui::motion::appear(
                popover(div().id("signature-help").occlude(), &theme, Surface::Small)
                    .max_w(zoomed(POPUP_MAX_WIDTH))
                    .px_2()
                    .py_1()
                    .font(font(mono))
                    .text_size(zoomed(12.5))
                    .child(StyledText::new(signature.label.clone()).with_highlights(highlights)),
                "signature-in",
                cx,
            ),
        )
        .with_priority(1)
        .into_any_element()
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
                        let style = theme.syntax_style(span.highlight.theme_keys())?;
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

/// Among `diagnostics`, the one that covers `cursor`, or else one that touches `line`, the most
/// serious first and the earliest among equals.
fn nearest_diagnostic<'a>(
    diagnostics: &'a [Diagnostic],
    cursor: usize,
    line: &Range<usize>,
) -> Option<&'a Diagnostic> {
    let best = |matching: &dyn Fn(&Diagnostic) -> bool| {
        diagnostics
            .iter()
            .filter(|diagnostic| matching(diagnostic))
            .min_by_key(|diagnostic| (diagnostic.severity, diagnostic.range.start))
    };
    best(&|diagnostic| diagnostic.range.start <= cursor && cursor <= diagnostic.range.end).or_else(
        || {
            best(&|diagnostic| {
                diagnostic.range.start <= line.end && line.start <= diagnostic.range.end
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagnostic(range: Range<usize>, message: &str) -> Diagnostic {
        Diagnostic {
            range,
            severity: Severity::Error,
            message: message.to_owned(),
            source: None,
            code: None,
            code_url: None,
            details: DiagnosticDetails::default(),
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
    fn a_point_after_digits_is_a_decimal_point_and_asks_for_nothing() {
        for number in ["1", "12", "0x1F", "1_000", "1e5", "x + 1", "(2", "[3, 4"] {
            assert!(is_decimal_point(number), "{number:?}");
        }
    }

    #[test]
    fn a_point_after_a_name_or_a_field_is_a_member_access() {
        for access in [
            "x", "value1", "_1", "self", "x.0", "t.0.1", "1.0", ")", "]", "", "x + ",
        ] {
            assert!(!is_decimal_point(access), "{access:?}");
        }
    }

    #[test]
    fn a_call_is_left_at_the_parenthesis_that_closes_it() {
        assert!(!left_call(""));
        assert!(!left_call("1.0, 2.0"));
        assert!(left_call("1.0, 2.0)"));
        assert!(left_call(")"));
        // A call inside it is closed with its own parenthesis.
        assert!(!left_call("a(b), c(d(e))"));
        assert!(left_call("a(b)) + 1"));
        assert!(!left_call("(a, b"));
    }

    #[test]
    fn parentheses_in_a_string_do_not_close_a_call() {
        assert!(!left_call(r#""a)", "b"#));
        assert!(!left_call(r#""say \") now", 1"#));
        assert!(left_call(r#""a)")"#));
    }

    #[test]
    fn the_diagnostic_under_the_cursor_is_explained_first() {
        let warning = Diagnostic {
            severity: Severity::Warning,
            ..diagnostic(4..8, "under the cursor")
        };
        let error = diagnostic(12..14, "elsewhere on the line");
        let all = [error, warning];
        let line = 0..20;
        assert_eq!(
            nearest_diagnostic(&all, 5, &line).map(|d| d.message.as_str()),
            Some("under the cursor")
        );
        // Away from both, the line's diagnostic is the one.
        assert_eq!(
            nearest_diagnostic(&all, 18, &line).map(|d| d.message.as_str()),
            Some("elsewhere on the line")
        );
        assert_eq!(nearest_diagnostic(&all, 30, &(25..40)), None);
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
            .edit([Edit {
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
    fn the_edits_of_a_fix_follow_the_text_like_the_diagnostic() {
        let mut buffer = Buffer::new("let a = 1;\nlet b = 2;\n");
        let mut with_fix = diagnostic(15..16, "b is never read");
        with_fix.details.fixes.push(Fix {
            title: "Rename".to_owned(),
            edits: vec![Edit {
                range: 15..16,
                text: "_b".to_owned(),
            }],
        });
        let mut features = Features::default();
        features.set_diagnostics("build", buffer.version(), vec![with_fix]);
        buffer
            .edit([Edit {
                range: 0..0,
                text: "// note\n".to_owned(),
            }])
            .expect("edit");

        let found = features.current(&buffer);

        assert_eq!(found[0].range, 23..24);
        assert_eq!(found[0].details.fixes[0].edits[0].range, 23..24);
        assert_eq!(found[0].details.fixes[0].edits[0].text, "_b");
    }

    #[test]
    fn words_stop_at_punctuation() {
        let mut buffer = Buffer::default();
        buffer
            .edit([Edit {
                range: 0..0,
                text: "self.value_1 + é".to_owned(),
            }])
            .expect("valid");
        assert_eq!(word_at(&buffer, 7, &[]), 5..12);
        assert_eq!(word_at(&buffer, 12, &[]), 5..12);
        assert_eq!(word_at(&buffer, 13, &[]), 13..13);
        assert_eq!(word_at(&buffer, buffer.len(), &[]), 15..17);
    }

    #[test]
    fn words_include_the_characters_a_language_adds() {
        let mut buffer = Buffer::default();
        buffer
            .edit([Edit {
                range: 0..0,
                text: "a { font-size: 1px }".to_owned(),
            }])
            .expect("valid");
        assert_eq!(word_at(&buffer, 6, &[]), 4..8);
        assert_eq!(word_at(&buffer, 6, &['-']), 4..13);
        assert!(is_word_char('-', &['-']));
        assert!(!is_word_char('-', &[]));
    }
}
