//! The hover popup: what a language server and the diagnostics say about the
//! text under the pointer, drawn in a card above the editor.

mod content;
mod render;

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use vireo_ui::OnLink;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Anchor, AnyElement, Bounds, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Pixels, Point, StatefulInteractiveElement as _, Styled as _, Window, anchored, deferred, div,
    point, px, size,
};

use self::content::Content;
use self::render::Painter;
use crate::features::{Diagnostic, word_at};
use crate::view::{EditorEvent, EditorView};

const HOVER_DELAY: Duration = Duration::from_millis(350);
const POPUP_MAX_WIDTH: f32 = 560.0;
const POPUP_MAX_HEIGHT: f32 = 360.0;

pub(crate) struct Hover {
    /// Tells this popup from earlier ones, so none inherits another's
    /// scroll position or text selection.
    serial: u64,
    /// Text range the popup describes; moving off it closes the popup.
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

impl EditorView {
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
        self.features.hover_serial += 1;
        self.features.hover = Some(Hover {
            serial: self.features.hover_serial,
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
        if let Some(hover) = self.features.hover.as_mut()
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

    pub(crate) fn hover_left(&mut self, cx: &mut Context<Self>) {
        if !self.features.hover_over_popup && self.features.hover.take().is_some() {
            cx.notify();
        }
        self.features.hover_pending = None;
        self.features.hover_timer = None;
    }

    /// Opens a link of the popup: the workspace decides what it means.
    fn open_link(&mut self, target: &str, cx: &mut Context<Self>) {
        self.dismiss_popups(cx);
        cx.emit(EditorEvent::LinkClicked {
            target: target.to_owned(),
        });
    }

    pub(crate) fn render_hover(
        &mut self,
        origin: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(hover) = self.features.hover.as_ref() else {
            return div().into_any_element();
        };
        let serial = hover.serial;
        let view = cx.entity().downgrade();
        let on_link: OnLink = Rc::new(move |target, _, cx| {
            let _ = view.update(cx, |this, cx| this.open_link(target, cx));
        });
        let sections = Painter::new(on_link, cx).sections(&hover.diagnostics, &hover.content, cx);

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
                        .occlude()
                        .max_w(px(POPUP_MAX_WIDTH))
                        .max_h(px(POPUP_MAX_HEIGHT))
                        .overflow_y_scroll()
                        .px(px(12.0))
                        .py(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .border_1()
                        .border_color(theme.border)
                        .rounded(px(8.0))
                        .shadow_lg()
                        .cursor_text()
                        .text_size(px(13.0))
                        .line_height(px(19.5))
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
