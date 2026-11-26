//! Typing on the canvas: new text, text that is already there, and the label of a shape. One
//! box is typed in, put where the words are, and what is typed goes into the drawing when the
//! box is left.
//!
//! What the words are is kept in the drawing as plain text, so that something that finds
//! places in it, such as references to files, has the text of an element to read.

use vireo_scratchpad::{Element, Pt, Shape, text_extent};
use vireo_ui::form::TextField;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    Context, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Styled as _,
    Window, div, px,
};

use super::DrawView;
use crate::scratchpad::canvas::ink_color;

/// How wide the box is typed in at the least, in pixels.
const LEAST_WIDTH: f32 = 120.0;
/// How much room the box keeps beyond what is typed, in pixels.
const ROOM: f32 = 48.0;

/// What is being typed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Words {
    /// New text, whose top left corner is at a canvas point.
    New(Pt),
    /// The text of an element, by its key.
    Text(u64),
    /// The label of a shape, by its key.
    Label(u64),
}

impl DrawView {
    /// Starts typing new text with its top left corner at `at`.
    pub(super) fn begin_text(&mut self, at: Pt, window: &mut Window, cx: &mut Context<Self>) {
        self.start_typing(Words::New(at), "", window, cx);
    }

    /// Starts typing over the text of the element `key`.
    pub(super) fn edit_text(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let text = match self.board.element(key).map(|element| &element.shape) {
            Some(Shape::Text { text, .. }) => text.clone(),
            _ => return,
        };
        self.start_typing(Words::Text(key), &text, window, cx);
    }

    /// Starts typing the label of the shape `key`.
    pub(super) fn edit_label(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let label = match self.board.element(key) {
            Some(element) if element.shape.is_box() => element.label.clone(),
            _ => return,
        };
        self.start_typing(Words::Label(key), &label, window, cx);
    }

    /// Types over what is picked when it is alone and has words, as Enter asks.
    pub(super) fn edit_picked(
        &mut self,
        _: &super::EditWords,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let [key] = self.selected.as_slice() else {
            return;
        };
        let key = *key;
        match self
            .board
            .element(key)
            .map(|element| matches!(element.shape, Shape::Text { .. }))
        {
            Some(true) => self.edit_text(key, window, cx),
            Some(false) => self.edit_label(key, window, cx),
            None => {}
        }
    }

    fn start_typing(
        &mut self,
        words: Words,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_words(window, cx);
        self.editing = Some(words);
        self.words
            .update(cx, |input, cx| input.set_value(text, window, cx));
        // A box that has not been drawn yet does not take the focus.
        let input = self.words.clone();
        window.on_next_frame(move |window, cx| {
            input.update(cx, |input, cx| input.focus(window, cx));
        });
        cx.notify();
    }

    /// Puts what was typed into the drawing, and ends the typing.
    pub(super) fn commit_words(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        let value = self.words.read(cx).value().to_string();
        match editing {
            Words::New(at) => {
                if let Some(shape) = Shape::text(at, &value, self.style.text_size) {
                    let element = self.board.add(shape, &self.style);
                    if !self.sticky {
                        self.tool = vireo_scratchpad::Tool::Select;
                        self.selected = vec![element.key];
                    }
                    self.changed(cx);
                }
            }
            Words::Text(key) => {
                if value.trim().is_empty() {
                    self.board.remove(&[key]);
                    self.selected.retain(|picked| *picked != key);
                    self.changed(cx);
                } else if self.board.set_text(key, &value) {
                    self.changed(cx);
                }
            }
            Words::Label(key) => {
                if self.board.set_label(key, &value) {
                    self.changed(cx);
                }
            }
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Hides what the box that is typed in stands over: the text that is being typed over, and
    /// the label that is being typed again.
    pub(super) fn hide_edited(&self, editing: &Words, put: &mut impl FnMut(u64, Option<Element>)) {
        match editing {
            Words::New(_) => {}
            Words::Text(key) => {
                if let Some(element) = self.board.element(*key) {
                    put(element.id, None);
                }
            }
            Words::Label(key) => {
                if let Some(element) = self.board.element(*key) {
                    let mut bare = (**element).clone();
                    bare.label.clear();
                    put(element.id, Some(bare));
                }
            }
        }
    }

    /// The box that is typed in, at the place the words will have on the canvas.
    pub(super) fn render_words_box(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let editing = self.editing?;
        let theme = cx.theme().clone();
        let view = self.view();
        let typed = self.words.read(cx).value().to_string();
        let (at, size, ink, centered) = match editing {
            Words::New(at) => (at, self.style.text_size, self.style.ink, false),
            Words::Text(key) => {
                let element = self.board.element(key)?;
                let Shape::Text { at, size, .. } = &element.shape else {
                    return None;
                };
                (*at, *size, element.ink, false)
            }
            Words::Label(key) => {
                let element = self.board.element(key)?;
                (element.middle()?, element.label_size, element.ink, true)
            }
        };
        let font = (size * view.zoom).max(10.0);
        let extent = text_extent(&typed, size);
        let width = (extent[0] * view.zoom + ROOM).max(LEAST_WIDTH);
        let local = view.to_screen(at);
        let (left, top) = if centered {
            (local[0] - width / 2.0, local[1] - font * 0.65)
        } else {
            (local[0], local[1])
        };
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .border_b_1()
                .border_color(theme.primary)
                .text_size(px(font))
                .text_color(ink_color(ink, &theme))
                .child(
                    TextField::new("draw-text", &self.words)
                        .bare(true)
                        .text_size(px(font)),
                )
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.commit_words(window, cx);
                    }
                })),
        )
    }
}
