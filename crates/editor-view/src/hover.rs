//! The hover popup: what a language server and the diagnostics say about the
//! text under the pointer, drawn in a card above the editor.
//!
//! The popup opens once the pointer rests on a word, stays while the pointer
//! travels from the word into it, and can be selected from, scrolled and
//! followed through its links. It is also available from the keyboard.

mod content;
mod render;
mod tracker;

use std::ops::Range;
use std::rc::Rc;

use vireo_ui::OnLink;
use vireo_ui::gpui::base::TextSelection;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Anchor, AnyElement, App, Bounds, ClipboardItem, Context, Div, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _, Pixels,
    Point, ScrollHandle, Stateful, StatefulInteractiveElement as _, Styled as _, Task, Window,
    anchored, canvas, deferred, div, point, px, size,
};

use self::content::Content;
use self::render::Painter;
use self::tracker::{Delay, Pointer, Step, Tracker, corridor};
use crate::actions::{
    CollapseSelections, Copy as CopyAction, End, Home, MoveDown, MoveUp, PageDown, PageUp,
    ShowHover,
};
use crate::features::{Diagnostic, word_at};
use crate::view::{EditorEvent, EditorView};

const POPUP_MAX_WIDTH: f32 = 560.0;
const POPUP_MAX_HEIGHT: f32 = 360.0;
/// Pixels an arrow key scrolls the popup by.
const SCROLL_STEP: f32 = 40.0;

pub(crate) struct Hover {
    /// Tells this popup from earlier ones, so none inherits another's
    /// scroll position or text selection.
    serial: u64,
    /// Text range the popup describes.
    range: Range<usize>,
    diagnostics: Vec<Diagnostic>,
    content: Content,
}

impl Hover {
    pub(crate) fn range_start(&self) -> usize {
        self.range.start
    }

    /// Whether there is anything to show yet.
    pub(crate) fn has_content(&self) -> bool {
        !self.content.is_empty() || !self.diagnostics.is_empty()
    }
}

/// Everything the view keeps about the hover popup.
#[derive(Default)]
pub(crate) struct HoverState {
    tracker: Tracker,
    hover: Option<Hover>,
    serial: u64,
    /// The running delay: before opening, or before closing.
    timer: Option<Task<()>>,
    /// Where the popup was drawn last frame.
    bounds: Option<Bounds<Pixels>>,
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
        self.tracker.dismiss();
        self.timer = None;
        self.bounds = None;
        self.focus_pending = false;
        self.hover.take().is_some()
    }

    fn over_popup(&self, position: Point<Pixels>) -> bool {
        self.bounds.is_some_and(|bounds| bounds.contains(&position))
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
        let step = self.features.hover.tracker.pointer(pointer);
        self.hover_step(step, window, cx);
    }

    /// The pointer left the editor, perhaps for the popup.
    pub(crate) fn hover_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fold_ui.hovered {
            self.fold_ui.hovered = false;
            cx.notify();
        }
        let pointer = if self.features.hover.over_popup(window.mouse_position()) {
            Pointer::Popup
        } else {
            Pointer::Away
        };
        let step = self.features.hover.tracker.pointer(pointer);
        self.hover_step(step, window, cx);
    }

    fn classify_pointer(&mut self, position: Point<Pixels>, window: &Window) -> Pointer {
        if self.features.hover.over_popup(position) {
            Pointer::Popup
        } else if let Some(word) = self.hover_target(position, window) {
            Pointer::Word(word)
        } else if self.in_corridor(position, window) {
            Pointer::Corridor
        } else {
            Pointer::Away
        }
    }

    /// Whether `position` is between the open popup and the word it is for.
    fn in_corridor(&mut self, position: Point<Pixels>, window: &Window) -> bool {
        let (Some(range), Some(popup), Some(layout)) = (
            self.features.hover.tracker.range().cloned(),
            self.features.hover.bounds,
            self.layout,
        ) else {
            return false;
        };
        let (Some(left), Some(right)) = (
            self.position_of(range.start, window),
            self.position_of(range.end, window),
        ) else {
            return false;
        };
        let word = Bounds::from_corners(
            left,
            point(
                right.x.max(left.x + px(1.0)),
                left.y + px(layout.line_height),
            ),
        );
        corridor(word, popup).contains(&position)
    }

    /// Does what the tracker asked for.
    fn hover_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        match step {
            Step::Nothing => {}
            Step::CancelWait => self.features.hover.timer = None,
            Step::Wait(delay) => {
                self.features.hover.timer = Some(cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(delay.duration()).await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.hover_elapsed(delay, window, cx);
                    });
                }));
            }
            Step::Open(range) => {
                self.features.hover.timer = None;
                self.open_hover(range, cx);
            }
            Step::Close => {
                self.features.hover.dismiss();
                cx.notify();
                // The pointer may already rest on another word.
                if let Some(position) = self.features.hover.pointer {
                    self.hover_moved(position, window, cx);
                }
            }
        }
    }

    fn hover_elapsed(&mut self, delay: Delay, window: &mut Window, cx: &mut Context<Self>) {
        self.features.hover.timer = None;
        let over_popup = self.features.hover.over_popup(window.mouse_position());
        let step = self.features.hover.tracker.elapsed(delay, over_popup);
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
        let buffer = self.editor().buffer();
        let diagnostic = self
            .features
            .current(buffer)
            .into_iter()
            .find(|diagnostic| diagnostic.range.start <= offset && offset < diagnostic.range.end)
            .map(|diagnostic| diagnostic.range);
        let word = word_at(buffer, offset);
        diagnostic.or((!word.is_empty()).then_some(word))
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
        let state = &mut self.features.hover;
        state.serial += 1;
        state.scroll.set_offset(point(px(0.0), px(0.0)));
        state.hover = Some(Hover {
            serial: state.serial,
            range: range.clone(),
            diagnostics,
            content: Content::default(),
        });
        cx.emit(EditorEvent::HoverRequested {
            offset: range.start,
        });
        cx.notify();
    }

    /// Shows `text` (Markdown) for the hover requested at `offset`. Late
    /// answers for a word the pointer already left are dropped.
    pub fn show_hover(&mut self, offset: usize, text: &str, cx: &mut Context<Self>) {
        if let Some(hover) = self.features.hover.hover.as_mut()
            && hover.range.start <= offset
            && offset <= hover.range.end
        {
            let content = Content::parse(text);
            if !content.is_empty() {
                hover.content = content;
                cx.notify();
            }
        }
    }

    /// Closes the popup, as typing, scrolling or an edit does.
    pub(crate) fn clear_hover(&mut self) {
        self.features.hover.dismiss();
    }

    /// Shows the popup for the text at the cursor and moves the keyboard
    /// focus into it once it has something to say.
    pub(crate) fn show_hover_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let head = self.editor().selections().newest().head;
        let range = self.hover_range_at(head).unwrap_or(head..head);
        let step = self.features.hover.tracker.show_now(range);
        self.hover_step(step, window, cx);
        self.features.hover.focus_pending = true;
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
        let step = self.features.hover.tracker.pin();
        self.hover_step(step, window, cx);
        if let Some(focus) = &self.features.hover.focus {
            window.focus(focus, cx);
        }
    }

    /// Opens a link of the popup: the workspace decides what it means.
    fn open_link(&mut self, target: &str, cx: &mut Context<Self>) {
        self.dismiss_popups(cx);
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

    /// Copies what is selected in the popup.
    fn copy_hover(window: &mut Window, cx: &mut App) {
        let text = TextSelection::selected_text(window, cx);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(crate) fn render_hover(
        &mut self,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(hover) = self.features.hover.hover.as_ref() else {
            return div().into_any_element();
        };
        let serial = hover.serial;
        let view = cx.entity().downgrade();
        let on_link: OnLink = Rc::new({
            let view = view.clone();
            move |target, _, cx| {
                let _ = view.update(cx, |this, cx| this.open_link(target, cx));
            }
        });
        let sections = Painter::new(on_link, cx).sections(&hover.diagnostics, &hover.content, cx);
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
                let _ = view.update(cx, |this, _| this.features.hover.bounds = Some(bounds));
            },
        )
        .absolute()
        .size_full();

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
                        .id(("hover-popup", serial))
                        .track_focus(&focus)
                        .relative()
                        .occlude()
                        .max_w(px(POPUP_MAX_WIDTH))
                        .max_h(px(POPUP_MAX_HEIGHT))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(8.0))
                        .shadow_lg()
                        .cursor_text()
                        .text_size(px(13.0))
                        .line_height(px(19.5))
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
                                .id(("hover-scroll", serial))
                                .track_scroll(&self.features.hover.scroll)
                                .overflow_y_scroll()
                                .max_h(px(POPUP_MAX_HEIGHT - 2.0))
                                .px(px(12.0))
                                .py(px(10.0))
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .children(sections),
                        ),
                ),
        )
        .with_priority(1)
        .into_any_element()
    }
}

/// Whether a key pressed in the popup is for the text instead: the popup
/// gives way to the editor.
fn replaces_popup(event: &KeyDownEvent) -> bool {
    let keystroke = &event.keystroke;
    let modifiers = keystroke.modifiers;
    if modifiers.control || modifiers.platform || modifiers.alt {
        return false;
    }
    keystroke.key_char.is_some()
        || matches!(
            keystroke.key.as_str(),
            "left" | "right" | "backspace" | "delete" | "enter" | "tab"
        )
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
        if this.features.hover.focused(window) {
            EditorView::copy_hover(window, cx);
            cx.stop_propagation();
        }
    }))
    .on_action(cx.listener(|this, _: &ShowHover, window, cx| {
        this.show_hover_at_cursor(window, cx);
    }))
}
