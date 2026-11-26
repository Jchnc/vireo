//! Typing on the canvas: new text, text that is already there, and the label of a shape. One
//! box is typed in, put where the words are, and what is typed goes into the drawing when the
//! box is left.
//!
//! What the words are is kept in the drawing as text, in which a reference to a place in a file
//! is a link, so that what finds places in it has the text of an element to read. The box
//! shows each of them as a chip, and an `@` typed in it asks for the files to choose from.

use vireo_scratchpad::{Element, FileRef, LINE_HEIGHT, Pt, SCHEME, Shape, text_extent};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Context, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    ParentElement as _, Styled as _, Window, div, point, px,
};

use super::{DrawEvent, DrawView};
use crate::scratchpad::canvas::{Align, Block, chip_in, ink_color};
use crate::scratchpad::ref_field::{Ask, BLOCK_SIDE, Candidate};

/// How many rows the box typed in grows to before it scrolls.
pub(super) const MOST_ROWS: usize = 16;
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
    /// The folder of the project the drawing belongs to, which its references are kept inside of.
    pub(crate) fn home(&self) -> Option<&std::path::Path> {
        self.home.as_deref()
    }

    /// Shows the menu the window made for what the words being typed asked.
    pub(crate) fn offer(&mut self, ask: &Ask, items: Vec<Candidate>, cx: &mut Context<Self>) {
        self.words.offer(ask, items);
        cx.notify();
    }

    /// The reference whose chip is under the point `local` of the canvas, pixels from its
    /// corner, in a text of the drawing or the label of a shape.
    pub(super) fn chip_under(&self, local: Pt, window: &Window, cx: &App) -> Option<FileRef> {
        let view = self.view();
        let color = cx.theme().foreground;
        let over = point(px(local[0]), px(local[1]));
        self.board.elements().iter().rev().find_map(|element| {
            // Turned words are drawn from outlines, with no chips in them.
            if element.angle != 0.0 {
                return None;
            }
            let (text, at, size, align) = if let Shape::Text { at, text, size } = &element.shape {
                (text, *at, *size, Align::Left)
            } else {
                let extent = text_extent(&element.label, element.label_size);
                let middle = element.middle()?;
                let top = [middle[0], middle[1] - extent[1] / 2.0];
                (&element.label, top, element.label_size, Align::Center)
            };
            if !text.contains(SCHEME) {
                return None;
            }
            let origin = view.to_screen(at);
            let block = Block {
                text,
                at: point(px(origin[0]), px(origin[1])),
                size: px(size * view.zoom),
                align,
                color,
            };
            chip_in(window, cx, &block, over)
        })
    }

    /// Lets the menu of files that the words being typed asked for have a key, and whether it
    /// did.
    pub(super) fn menu_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let typing = self.editing.is_some()
            && self
                .words
                .input()
                .read(cx)
                .focus_handle(cx)
                .is_focused(window);
        let taken = typing && self.words.keystroke(keystroke, window, cx);
        if taken {
            cx.notify();
        }
        taken
    }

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
        self.words.set_text(text, window, cx);
        // A box that has not been drawn yet does not take the focus.
        let input = self.words.input().clone();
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
        let value = self.words.text(cx);
        self.words.dismiss();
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
        let typed = self.words.text(cx);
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
        let text_width = extent[0] * view.zoom;
        let width = if centered {
            text_width + 2.0 * BLOCK_SIDE + ROOM
        } else {
            (text_width + ROOM).max(LEAST_WIDTH)
        };
        // The rows of what is typed, a new line that has no letters yet included.
        let rows = typed.split('\n').count().clamp(1, MOST_ROWS);
        #[allow(clippy::cast_precision_loss)]
        let height = rows as f32 * font * LINE_HEIGHT;
        let local = view.to_screen(at);
        // The letters start where those of the committed text will, a side of room in.
        let (left, top) = if centered {
            (
                local[0] - text_width / 2.0 - BLOCK_SIDE,
                local[1] - height / 2.0,
            )
        } else {
            (local[0] - BLOCK_SIDE, local[1])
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
                .h(px(height))
                .line_height(px(font * LINE_HEIGHT))
                .child(self.words.render(
                    "draw-text",
                    (&self.tracker, self.home.clone()),
                    px(font),
                    {
                        let view = cx.entity().downgrade();
                        move |link, _, cx| {
                            let _ = view.update(cx, |_, cx| {
                                cx.emit(DrawEvent::OpenRef {
                                    link,
                                    beside: false,
                                });
                            });
                        }
                    },
                    {
                        let view = cx.entity().downgrade();
                        move |index, window, cx| {
                            let _ = view.update(cx, |this, cx| {
                                this.words.pick(index, window, cx);
                                cx.notify();
                            });
                        }
                    },
                    cx,
                ))
                .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if this.words.key(event, window, cx) {
                        cx.stop_propagation();
                        cx.notify();
                    } else if event.keystroke.key == "escape" {
                        this.commit_words(window, cx);
                    }
                })),
        )
    }
}
