//! The hover popup: what a language server and the diagnostics say about the
//! text under the pointer, drawn in a card above the editor.
//!
//! The popup opens once the pointer rests on a word, stays while the pointer
//! travels from the word into it, and can be selected from, scrolled and
//! followed through its links. It is also available from the keyboard.

mod content;
mod render;

use std::ops::Range;
use std::rc::Rc;

use vireo_language::{Documentation, SYMBOL_LINK};
use vireo_ui::gpui::{
    Anchor, AnyElement, Bounds, Context, Div, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, KeyDownEvent, ModifiersChangedEvent, MouseButton, ParentElement as _, Pixels,
    Point, ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, Window, anchored,
    canvas, div, point, px, size,
};
use vireo_ui::{OnLink, popup_scrollbar};

pub(crate) use self::content::Content;
use self::render::FOOTER_HEIGHT;
pub(crate) use self::render::{DEFINITION_TARGET, Painter, Tone, explain_index, fix_index};
use crate::actions::{
    CollapseSelections, Copy as CopyAction, End, Home, MoveDown, MoveUp, PageDown, PageUp,
    ShowHover,
};
use crate::features::Diagnostic;
use vireo_ui::motion::appear;
use vireo_ui::overlay::overlay;
use vireo_ui::popup::{Delay, Pointer, Step, Sticky, types_text};
use vireo_ui::zoom::zoomed;

use crate::popup::{card, copy_selection};
use crate::view::{EditorEvent, EditorView};

const POPUP_MAX_WIDTH: f32 = 560.0;
const POPUP_MAX_HEIGHT: f32 = 360.0;
/// Pixels an arrow key scrolls the popup by.
const SCROLL_STEP: f32 = 40.0;

/// What the source itself documents about the hovered word, for when a
/// language server has nothing to add.
struct Local {
    docs: Documentation,
    /// Name of the language, for highlighting the signature.
    language: String,
}

impl Local {
    /// The signature, and the documentation under it when there is any.
    fn content(&self) -> Content {
        let docs = &self.docs;
        let mut text = format!("```{}\n{}\n```", self.language, docs.signature);
        if !docs.markdown.is_empty() {
            text.push_str("\n\n---\n\n");
            text.push_str(&docs.markdown);
        }
        Content::parse(&text)
    }

    /// The documentation alone.
    fn prose(&self) -> Content {
        Content::parse(&self.docs.markdown)
    }
}

/// Where the hovered symbol is defined, which the foot of the popup offers to go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    /// What the place is called, such as `src/main.ts:12`.
    pub(crate) label: String,
    /// The link that opens it.
    pub(crate) target: String,
}

pub(crate) struct Hover {
    /// Tells this popup from earlier ones, so none inherits another's
    /// scroll position or text selection.
    serial: u64,
    /// Text range the popup describes.
    range: Range<usize>,
    diagnostics: Vec<Diagnostic>,
    content: Content,
    /// Where the symbol is defined, when it is somewhere else than here.
    definition: Option<Place>,
    local: Option<Local>,
    /// The source of the definition, while Ctrl is held.
    peek: Option<Content>,
    /// Whether the definition was asked for.
    peeked: bool,
    /// Whether the popup opened from a diagnostic written after its line,
    /// which it then hangs from.
    inline: bool,
}

impl Hover {
    /// Whether there is anything to show yet.
    pub(crate) fn has_content(&self) -> bool {
        !self.content.is_empty() || !self.diagnostics.is_empty() || self.peek.is_some()
    }

    /// What the popup says, with the definition below it.
    fn shown_content(&self) -> Content {
        let mut content = self.content.clone();
        if let Some(peek) = &self.peek {
            content.append(peek.clone());
        }
        content
    }
}

/// Everything the view keeps about the hover popup.
#[derive(Default)]
pub(crate) struct HoverState {
    sticky: Sticky<Range<usize>>,
    hover: Option<Hover>,
    serial: u64,
    /// The last pointer position over the editor.
    pointer: Option<Point<Pixels>>,
    focus: Option<FocusHandle>,
    /// The popup takes the keyboard focus once it has something to show.
    focus_pending: bool,
    scroll: ScrollHandle,
}

impl HoverState {
    /// Whether a popup with something in it is showing.
    pub(crate) fn is_visible(&self) -> bool {
        self.hover.as_ref().is_some_and(Hover::has_content)
    }

    /// The popup to draw, once it has something to say.
    pub(crate) fn shown(&self) -> Option<&Hover> {
        self.hover.as_ref().filter(|hover| hover.has_content())
    }

    /// Removes the popup and forgets what led to it; whether it was open.
    pub(crate) fn dismiss(&mut self) -> bool {
        self.sticky.reset();
        self.focus_pending = false;
        self.hover.take().is_some()
    }

    fn focused(&self, window: &Window) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window))
    }
}

impl EditorView {
    /// Reacts to the pointer moving over the editor.
    pub(crate) fn hover_moved(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.features.hover.pointer = Some(position);
        let pointer = self.classify_pointer(position, window);
        let step = self.features.hover.sticky.tracker.pointer(pointer);
        self.hover_step(step, window, cx);
    }

    /// The pointer left the editor, perhaps for the popup.
    pub(crate) fn hover_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fold_ui.hovered {
            self.fold_ui.hovered = false;
            cx.notify();
        }
        let pointer = if self
            .features
            .hover
            .sticky
            .over_popup(window.mouse_position())
        {
            Pointer::Popup
        } else {
            Pointer::Away
        };
        let step = self.features.hover.sticky.tracker.pointer(pointer);
        self.hover_step(step, window, cx);
    }

    fn classify_pointer(
        &mut self,
        position: Point<Pixels>,
        window: &Window,
    ) -> Pointer<Range<usize>> {
        if self.features.hover.sticky.over_popup(position) {
            Pointer::Popup
        } else if let Some(range) = self.inline_hit_at(position) {
            Pointer::Over(range)
        } else if let Some(word) = self.hover_target(position, window) {
            Pointer::Over(word)
        } else if self.in_corridor(position, window) {
            Pointer::Corridor
        } else {
            Pointer::Away
        }
    }

    /// Whether `position` is between the open popup and the word it is for.
    fn in_corridor(&mut self, position: Point<Pixels>, window: &Window) -> bool {
        let Some(range) = self.features.hover.sticky.tracker.target().cloned() else {
            return false;
        };
        let Some(anchor) = self.hover_anchor(&range, window) else {
            return false;
        };
        self.features.hover.sticky.in_corridor(position, anchor)
    }

    /// The box the popup for `range` hangs from: the diagnostic written
    /// after its line when it opened from there, else the text itself.
    fn hover_anchor(&mut self, range: &Range<usize>, window: &Window) -> Option<Bounds<Pixels>> {
        let inline = self
            .features
            .hover
            .shown()
            .is_some_and(|hover| hover.inline);
        if inline && let Some((bounds, _)) = self.inline.hits.iter().find(|(_, at)| at == range) {
            return Some(*bounds);
        }
        let left = self.position_of(range.start, window)?;
        let right = self.position_of(range.end, window)?;
        let line_height = self.layout?.line_height;
        Some(Bounds::from_corners(
            left,
            point(right.x.max(left.x + px(1.0)), left.y + px(line_height)),
        ))
    }

    /// Where the open popup hangs from.
    pub(crate) fn hover_origin(&mut self, window: &Window) -> Option<Point<Pixels>> {
        let range = self.features.hover.shown()?.range.clone();
        let inline = self.inline.hits.iter().find(|(_, at)| *at == range);
        match inline {
            Some((bounds, _)) if self.features.hover.shown()?.inline => Some(bounds.origin),
            _ => self.position_of(range.start, window),
        }
    }

    /// Does what the tracker asked for.
    fn hover_step(
        &mut self,
        step: Step<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_elapsed = Self::hover_elapsed;
        match self
            .features
            .hover
            .sticky
            .settle(step, window, cx, on_elapsed)
        {
            // A hover that comes due while the pointer is on the blame card, or after the card
            // was clicked, would close the card under the pointer: the card keeps its place.
            Some(Step::Open(_)) if self.blame_card_holds(window) => {
                self.features.hover.dismiss();
            }
            Some(Step::Open(range)) => {
                self.open_hover(range, cx);
                if window.modifiers().secondary(cx) {
                    self.request_peek(cx);
                }
            }
            Some(Step::Close) => {
                self.features.hover.dismiss();
                cx.notify();
                // The pointer may already rest on another word.
                if let Some(position) = self.features.hover.pointer {
                    self.hover_moved(position, window, cx);
                }
            }
            _ => {}
        }
    }

    fn hover_elapsed(&mut self, delay: Delay, window: &mut Window, cx: &mut Context<Self>) {
        let step = self
            .features
            .hover
            .sticky
            .elapsed(delay, window.mouse_position());
        self.hover_step(step, window, cx);
    }

    /// The word or diagnostic under the pointer, if the pointer is over text.
    fn hover_target(&mut self, position: Point<Pixels>, window: &Window) -> Option<Range<usize>> {
        let offset = self.offset_for_position(position, window)?;
        let range = self.hover_range_at(offset)?;
        // The offset under the pointer is the nearest one, even past the
        // end of a line; only a pointer actually over the range counts.
        let left = self.position_of(range.start, window)?;
        let right = self.position_of(range.end, window)?;
        let on_row = (left.y..=left.y + px(self.layout?.line_height)).contains(&position.y)
            || left.y != right.y;
        (on_row && position.x >= left.x && (position.x <= right.x || left.y != right.y))
            .then_some(range)
    }

    /// The diagnostic or word around `offset`.
    fn hover_range_at(&self, offset: usize) -> Option<Range<usize>> {
        let buffer = self.editor.buffer();
        // A hidden value is not hovered, whatever a server would say of it.
        let at = buffer.offset_to_point(offset);
        if self
            .censor
            .hidden_on(at.row)
            .is_some_and(|columns| columns.contains(&at.column))
        {
            return None;
        }
        target_at(
            self.word_at(offset),
            self.features.current(&buffer).iter(),
            offset,
        )
    }

    fn open_hover(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let buffer = self.editor.buffer();
        let diagnostics: Vec<Diagnostic> = self
            .features
            .current(&buffer)
            .iter()
            .filter(|diagnostic| {
                diagnostic.range.start < range.end.max(range.start + 1)
                    && range.start < diagnostic.range.end.max(diagnostic.range.start + 1)
            })
            .cloned()
            .collect();
        drop(buffer);
        let local = self.local_docs(range.start);
        let inline = self
            .features
            .hover
            .pointer
            .and_then(|pointer| self.inline_hit_at(pointer))
            .is_some_and(|hit| hit == range);
        // One popup at a time: the blame card gives way.
        self.dismiss_blame_card();
        let state = &mut self.features.hover;
        state.serial += 1;
        state.scroll.set_offset(point(px(0.0), px(0.0)));
        state.hover = Some(Hover {
            serial: state.serial,
            range: range.clone(),
            diagnostics,
            content: Content::default(),
            definition: None,
            local,
            peek: None,
            peeked: false,
            inline,
        });
        cx.emit(EditorEvent::HoverRequested {
            offset: range.start,
        });
        cx.notify();
    }

    /// What the source documents about the word at `offset`, when the syntax
    /// tree is up to date.
    fn local_docs(&self, offset: usize) -> Option<Local> {
        let (syntax, rope, version) = self.syntax.snapshot()?;
        (version == self.editor.buffer().version()).then_some(())?;
        Some(Local {
            docs: syntax.documentation_at(&rope, offset)?,
            language: syntax.language().name().to_lowercase(),
        })
    }

    /// Shows `text` (Markdown) for the hover requested at `offset`. Late
    /// answers for a word the pointer already left are dropped. An answer
    /// with a signature but no documentation gets what the source says
    /// about the word under it.
    pub fn show_hover(&mut self, offset: usize, text: &str, cx: &mut Context<Self>) {
        let snapshot = self.syntax.snapshot();
        let current = self.editor.buffer().version();
        // References in the text that no server resolved may be defined in
        // this file.
        let resolve = |name: &str| {
            let (syntax, rope, _) = snapshot
                .as_ref()
                .filter(|(_, _, version)| *version == current)?;
            let simple = name
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '$');
            let at = syntax
                .definition_of(rope, name, offset)
                .filter(|_| simple)?;
            Some(format!("{SYMBOL_LINK}{at}"))
        };
        let Some(hover) = self.features.hover.hover.as_mut() else {
            return;
        };
        if !(hover.range.start <= offset && offset <= hover.range.end) {
            return;
        }
        let mut content = Content::parse_with(text, &resolve);
        if content.is_empty() {
            // An answer that says nothing is no answer.
            self.hover_unanswered(offset, cx);
            return;
        }
        if !content.has_docs()
            && let Some(local) = &hover.local
        {
            content.append(local.prose());
        }
        hover.content = content;
        cx.notify();
    }

    /// The hover requested at `offset` got no answer, or is still waiting for
    /// one: the popup shows what the source says about the word, if anything,
    /// until an answer replaces it.
    pub fn hover_unanswered(&mut self, offset: usize, cx: &mut Context<Self>) {
        let place = self.local_place(offset);
        if let Some(hover) = self.features.hover.hover.as_mut()
            && hover.range.start <= offset
            && offset <= hover.range.end
            && hover.content.is_empty()
            && let Some(local) = &hover.local
        {
            hover.content = local.content();
            hover.definition = hover.definition.take().or(place);
            cx.notify();
        }
    }

    /// Where the word at `offset` is defined in this file, unless that is
    /// the word itself.
    fn local_place(&self, offset: usize) -> Option<Place> {
        let at = self.local_definition(offset)?;
        let word = self.word_at(offset);
        if word.contains(&at) {
            return None;
        }
        let line = self.editor.buffer().offset_to_point(at).row + 1;
        Some(Place {
            label: format!("line {line}"),
            target: format!("{SYMBOL_LINK}{at}"),
        })
    }

    /// Tells the popup requested at `offset` where the symbol is defined, to
    /// be offered at its foot.
    pub fn show_hover_definition(&mut self, offset: usize, label: String, target: String) {
        if let Some(hover) = self.features.hover.hover.as_mut()
            && hover.range.start <= offset
            && offset <= hover.range.end
        {
            hover.definition = Some(Place { label, target });
        }
    }

    /// Ctrl went down or up: the definition of the hovered word shows below the popup while it is
    /// held.
    pub(crate) fn peek_modifiers(&mut self, held: bool, cx: &mut Context<Self>) {
        if held {
            self.request_peek(cx);
        } else if let Some(hover) = self.features.hover.hover.as_mut()
            && (hover.peek.take().is_some() || std::mem::take(&mut hover.peeked))
        {
            cx.notify();
        }
    }

    fn request_peek(&mut self, cx: &mut Context<Self>) {
        if let Some(hover) = self.features.hover.hover.as_mut()
            && !std::mem::replace(&mut hover.peeked, true)
        {
            cx.emit(EditorEvent::DefinitionPeekRequested {
                offset: hover.range.start,
            });
        }
    }

    /// Shows `text` (Markdown), the source of the definition of the word hovered at `offset`,
    /// below the popup while Ctrl is still held.
    pub fn show_peek(&mut self, offset: usize, text: &str, cx: &mut Context<Self>) {
        if let Some(hover) = self.features.hover.hover.as_mut()
            && hover.peeked
            && hover.range.start <= offset
            && offset <= hover.range.end
        {
            let content = Content::parse(text);
            if !content.is_empty() {
                hover.peek = Some(content);
                cx.notify();
            }
        }
    }

    /// Goes to the symbol named at `offset` in a doc comment: its definition
    /// in this file, or wherever the language server says it is.
    pub fn follow_symbol(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.local_definition(offset) {
            Some(at) => self.select_range(at..at, window, cx),
            None => cx.emit(EditorEvent::DefinitionRequested { offset }),
        }
    }

    /// Where the name at `offset` is defined in this file, read from the
    /// syntax tree, for going to a definition without a language server.
    pub fn local_definition(&self, offset: usize) -> Option<usize> {
        let buffer = self.editor.buffer();
        let name = buffer.slice(self.word_at(offset)).to_string();
        if name.is_empty() {
            return None;
        }
        self.syntax
            .snapshot()
            .filter(|(_, _, version)| *version == buffer.version())
            .and_then(|(syntax, rope, _)| syntax.definition_of(&rope, &name, offset))
    }

    /// Goes to the definition of the name at `offset` in this file, when the
    /// syntax tree knows it; returns whether it did.
    pub fn go_to_local_definition(
        &mut self,
        offset: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) = self.local_definition(offset) else {
            return false;
        };
        self.select_range(at..at, window, cx);
        true
    }

    /// Closes the popup, as typing, scrolling or an edit does.
    pub(crate) fn clear_hover(&mut self) {
        self.features.hover.dismiss();
    }

    /// Shows the popup for the text at the cursor, and with `focus` moves the keyboard focus
    /// into it once it has something to say.
    pub(crate) fn show_hover_at_cursor(
        &mut self,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let head = self.editor().selections().newest().head;
        let range = self.hover_range_at(head).unwrap_or(head..head);
        let step = self.features.hover.sticky.tracker.show_now(range);
        self.hover_step(step, window, cx);
        self.features.hover.focus_pending = focus;
    }

    /// Hands the keyboard focus to the popup when it was asked for, and back
    /// to the editor once the popup is gone.
    pub(crate) fn sync_hover_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focus) = self.features.hover.focus.clone() else {
            return;
        };
        if self.features.hover.is_visible() {
            if std::mem::take(&mut self.features.hover.focus_pending) {
                window.focus(&focus, cx);
            }
        } else if self.features.hover.hover.is_none() && focus.is_focused(window) {
            window.focus(&self.focus_handle(cx), cx);
        }
    }

    /// A click in the popup: it takes the focus and stays until dismissed.
    fn hover_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let step = self.features.hover.sticky.tracker.pin();
        self.hover_step(step, window, cx);
        if let Some(focus) = &self.features.hover.focus {
            window.focus(focus, cx);
        }
    }

    /// Opens a link of the popup: the workspace decides what it means.
    pub(crate) fn open_link(&mut self, target: &str, window: &Window, cx: &mut Context<Self>) {
        let hovered = |this: &Self, index: usize| {
            this.features
                .hover
                .hover
                .as_ref()
                .and_then(|hover| hover.diagnostics.get(index))
                .cloned()
        };
        if let Some((index, fix)) = fix_index(target) {
            let fix = hovered(self, index)
                .and_then(|diagnostic| diagnostic.details.fixes.get(fix).cloned());
            self.dismiss_popups(cx);
            if let Some(fix) = fix {
                self.apply_fix(&fix, window, cx);
            }
            return;
        }
        if target == DEFINITION_TARGET {
            let offset = self
                .features
                .hover
                .hover
                .as_ref()
                .map(|hover| hover.range.start);
            self.dismiss_popups(cx);
            if let Some(offset) = offset {
                cx.emit(EditorEvent::DefinitionRequested { offset });
            }
            return;
        }
        let explained = explain_index(target).and_then(|index| hovered(self, index));
        self.dismiss_popups(cx);
        if let Some(diagnostic) = explained {
            cx.emit(EditorEvent::ExplainRequested { diagnostic });
            return;
        }
        cx.emit(EditorEvent::LinkClicked {
            target: target.to_owned(),
        });
    }

    /// Scrolls the popup by `delta` pixels, or by a page of it.
    fn scroll_hover(&mut self, delta: Option<f32>, direction: f32, cx: &mut Context<Self>) {
        let scroll = &self.features.hover.scroll;
        let page = scroll.bounds().size.height.as_f32() - SCROLL_STEP;
        let delta = delta.unwrap_or(page.max(SCROLL_STEP)) * direction;
        let max = scroll.max_offset().y;
        let offset = scroll.offset();
        scroll.set_offset(point(
            offset.x,
            (offset.y - px(delta)).clamp(-max.max(px(0.0)), px(0.0)),
        ));
        cx.notify();
    }

    pub(crate) fn render_hover(
        &mut self,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(hover) = self.features.hover.hover.as_ref() else {
            return div().into_any_element();
        };
        let serial = hover.serial;
        let view = cx.entity().downgrade();
        let on_link: OnLink = Rc::new({
            let view = view.clone();
            move |target, window, cx| {
                let _ = view.update(cx, |this, cx| this.open_link(target, window, cx));
            }
        });
        let painter = Painter::new("hover-text", self.code_font(cx), on_link, cx);
        let sections = painter.sections(&hover.diagnostics, &hover.shown_content(), cx);
        // A popup that says nothing else has no use for a way out of it.
        let footer = hover
            .definition
            .as_ref()
            .filter(|_| !sections.is_empty())
            .map(|place| painter.definition_footer(place));
        let scroll_height = POPUP_MAX_HEIGHT - 2.0 - footer.as_ref().map_or(0.0, |_| FOOTER_HEIGHT);
        let focus = self
            .features
            .hover
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        // Where the popup lands is only known once it is laid out.
        let probe = canvas(
            |_, _, _| {},
            move |bounds, (), _, cx| {
                let _ = view.update(cx, |this, _| {
                    this.features.hover.sticky.set_bounds(Some(bounds));
                });
            },
        )
        .absolute()
        .size_full();

        let line_height = self.layout.map_or(20.0, |layout| layout.line_height);
        // Below the hovered line, or above it when the window ends first.
        let line = Bounds::new(origin, size(px(1.0), px(line_height)));
        overlay(
            anchored()
                .attach(line, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .offset(point(zoomed(-8.0), zoomed(2.0)))
                .snap_to_window_with_margin(zoomed(8.0)),
            appear(
                card(("hover-popup", serial), cx)
                    .track_focus(&focus)
                    .max_w(zoomed(POPUP_MAX_WIDTH))
                    .max_h(zoomed(POPUP_MAX_HEIGHT))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.hover_pressed(window, cx)),
                    )
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.dismiss_popups(cx)))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if replaces_popup(event) {
                            this.dismiss_popups(cx);
                        }
                    }))
                    .child(probe)
                    .child(
                        div()
                            .relative()
                            .child(popup_scrollbar(
                                ("hover-bar", serial),
                                &self.features.hover.scroll,
                            ))
                            .child(
                                div()
                                    .id(("hover-scroll", serial))
                                    .track_scroll(&self.features.hover.scroll)
                                    .overflow_y_scroll()
                                    .max_h(zoomed(scroll_height))
                                    .px(zoomed(12.0))
                                    .py(zoomed(10.0))
                                    .flex()
                                    .flex_col()
                                    .gap(zoomed(8.0))
                                    .children(sections),
                            ),
                    )
                    .children(footer),
                ("hover-in", serial),
                cx,
            ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// What a hover at `offset` is about: the `word` there, or the diagnostic over it where there is
/// no word.
///
/// The word is what a server is asked about even where a diagnostic spans more than that word:
/// asked about the start of a long one, the server would describe another symbol than the one
/// hovered.
fn target_at<'a>(
    word: Range<usize>,
    mut diagnostics: impl Iterator<Item = &'a Diagnostic>,
    offset: usize,
) -> Option<Range<usize>> {
    if !word.is_empty() {
        return Some(word);
    }
    diagnostics
        .find(|diagnostic| diagnostic.range.start <= offset && offset < diagnostic.range.end)
        .map(|diagnostic| diagnostic.range.clone())
}

/// Whether a key pressed in the popup is for the text instead: the popup
/// gives way to the editor.
pub(crate) fn replaces_popup(event: &KeyDownEvent) -> bool {
    types_text(&event.keystroke)
}

/// The pointer leaving the editor, which the popups and the gutter need to hear of, and Ctrl
/// going down or up, which shows the definition below the hover popup.
pub(crate) fn hover_pointer(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    root.on_modifiers_changed(
        cx.listener(|this, event: &ModifiersChangedEvent, window, cx| {
            let held = event.modifiers.secondary(cx);
            this.peek_modifiers(held, cx);
            let pointer = Some(window.mouse_position());
            this.track_link(pointer, held, window, cx);
        }),
    )
    .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
        if !*hovered {
            this.hover_left(window, cx);
            let held = window.modifiers().secondary(cx);
            this.track_link(None, held, window, cx);
            this.track_change_hover(None, cx);
            this.blame_pointer_left(window, cx);
        }
    }))
}

/// While the popup is up, Escape closes it; once it has the focus, the keys
/// that move through text scroll it instead, and copying takes its
/// selection.
pub(crate) fn hover_keys(root: Stateful<Div>, cx: &mut Context<EditorView>) -> Stateful<Div> {
    // A key that scrolls the popup when it has the focus.
    let scroll = |delta: Option<f32>, direction: f32| {
        move |this: &mut EditorView, window: &mut Window, cx: &mut Context<EditorView>| {
            if this.features.hover.focused(window) {
                this.scroll_hover(delta, direction, cx);
                cx.stop_propagation();
            }
        }
    };
    let (up, down) = (
        scroll(Some(SCROLL_STEP), -1.0),
        scroll(Some(SCROLL_STEP), 1.0),
    );
    let (page_up, page_down) = (scroll(None, -1.0), scroll(None, 1.0));
    let (top, bottom) = (scroll(Some(f32::MAX), -1.0), scroll(Some(f32::MAX), 1.0));
    root.capture_action(cx.listener(|this, _: &CollapseSelections, _, cx| {
        if this.features.hover.is_visible() {
            this.dismiss_popups(cx);
            cx.stop_propagation();
        }
    }))
    .capture_action(cx.listener(move |this, _: &MoveUp, window, cx| up(this, window, cx)))
    .capture_action(cx.listener(move |this, _: &MoveDown, window, cx| down(this, window, cx)))
    .capture_action(cx.listener(move |this, _: &PageUp, window, cx| page_up(this, window, cx)))
    .capture_action(cx.listener(move |this, _: &PageDown, window, cx| {
        page_down(this, window, cx);
    }))
    .capture_action(cx.listener(move |this, _: &Home, window, cx| top(this, window, cx)))
    .capture_action(cx.listener(move |this, _: &End, window, cx| bottom(this, window, cx)))
    .capture_action(cx.listener(|this, _: &CopyAction, window, cx| {
        if this.features.hover.focused(window) && copy_selection(window, cx) {
            cx.stop_propagation();
        }
    }))
    .on_action(cx.listener(|this, _: &ShowHover, window, cx| {
        this.show_hover_at_cursor(true, window, cx);
    }))
}

#[cfg(test)]
mod tests {
    use vireo_markdown::Block;

    use super::*;

    fn local() -> Local {
        Local {
            docs: Documentation {
                signature: "export const f = (a: string) =>".to_owned(),
                markdown: "Does f.\n\n*@param* `a` \u{2014} one".to_owned(),
                name: 13..14,
            },
            language: "typescript".to_owned(),
        }
    }

    #[test]
    fn source_docs_show_the_signature_above_the_prose() {
        let content = local().content();
        assert!(matches!(
            &content.blocks[0],
            Block::Code { language, code, .. }
                if language.as_deref() == Some("typescript") && code == "export const f = (a: string) =>"
        ));
        assert!(matches!(content.blocks[1], Block::Rule { .. }));
        assert!(content.has_docs());
    }

    #[test]
    fn a_declaration_without_docs_shows_its_signature_alone() {
        let mut bare = local();
        bare.docs.markdown.clear();
        let content = bare.content();
        assert_eq!(content.blocks.len(), 1);
        assert!(matches!(
            &content.blocks[0],
            Block::Code { code, .. } if code == "export const f = (a: string) =>"
        ));
        assert!(!content.has_docs());
        // With nothing to add under a server's signature either.
        assert!(bare.prose().is_empty());
    }

    #[test]
    fn what_typescript_language_server_answers_reads_as_a_signature_and_its_docs() {
        // As the server wrote it, with no divider between the signature and the prose.
        let text = "```typescript\nconst residentialTypes: readonly [\"apartment\", \"house\"]\n```\nThe types people live in, in the order they are listed.";
        let content = Content::parse(text);
        assert!(content.has_docs());
        assert!(matches!(
            &content.blocks[0],
            Block::Code { language, code, .. }
                if language.as_deref() == Some("typescript") && code.starts_with("const residentialTypes:")
        ));
        assert!(matches!(content.blocks[1], Block::Rule { .. }));
        // A signature with no prose has none of the divider.
        let bare = Content::parse("```typescript\nconst tenures: readonly [\"freehold\"]\n```");
        assert_eq!(bare.blocks.len(), 1);
        assert!(!bare.has_docs());
    }

    fn diagnostic(range: Range<usize>) -> Diagnostic {
        Diagnostic {
            range,
            severity: crate::features::Severity::Error,
            message: "does not satisfy the constraint".to_owned(),
            source: None,
            code: None,
            code_url: None,
            details: crate::features::DiagnosticDetails::default(),
        }
    }

    #[test]
    fn a_word_inside_a_long_diagnostic_is_what_is_hovered() {
        // A diagnostic over a whole statement, with the pointer on `Tenure` inside it.
        let long = diagnostic(0..60);
        assert_eq!(target_at(30..36, [&long].into_iter(), 32), Some(30..36));
    }

    #[test]
    fn a_diagnostic_stands_for_text_that_is_no_word() {
        let on_space = diagnostic(10..14);
        assert_eq!(target_at(12..12, [&on_space].into_iter(), 12), Some(10..14));
        assert_eq!(target_at(12..12, [&on_space].into_iter(), 20), None);
        assert_eq!(target_at(12..12, std::iter::empty(), 12), None);
    }

    #[test]
    fn the_prose_alone_has_no_signature() {
        let prose = local().prose();
        assert!(prose.has_docs());
        assert!(
            !prose
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Code { .. }))
        );
    }

    #[test]
    fn a_server_signature_takes_the_source_prose_under_a_divider() {
        let mut served = Content::parse("```typescript\nconst f: (a: string) => string\n```");
        assert!(!served.has_docs());
        served.append(local().prose());
        assert!(served.has_docs());
        assert!(matches!(served.blocks[1], Block::Rule { .. }));
        // The signature, a divider, the sentence, the heading of the parameters and their list.
        assert_eq!(served.blocks.len(), 5);
    }

    #[test]
    fn a_long_hover_is_read_in_a_fraction_of_a_frame() {
        use std::fmt::Write as _;
        // What a server writes for a type with its fields and docs: code, prose and a list.
        let mut text = String::from(
            "```rust
pub struct Config {
",
        );
        for field in 0..60 {
            writeln!(text, "    pub field_{field}: Option<Vec<String>>,").expect("a string");
        }
        text.push_str(
            "}
```

---

",
        );
        for line in 0..80 {
            writeln!(
                text,
                "- `field_{line}` holds *the* **{line}th** value, see [`Other`](https://example.com/{line})."
            )
            .expect("a string");
        }

        let started = std::time::Instant::now();
        let content = Content::parse(&text);
        eprintln!(
            "{:?} to read {} bytes of hover",
            started.elapsed(),
            text.len()
        );

        assert!(content.blocks.len() >= 3);
        // A debug build is far slower than the one that is used.
        assert!(started.elapsed() < std::time::Duration::from_millis(400));
    }
}
