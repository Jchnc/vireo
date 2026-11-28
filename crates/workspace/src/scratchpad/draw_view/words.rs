//! Typing on the canvas: new text, text that is already there, and the label of a shape. One
//! box is typed in, put where the words are, and what is typed goes into the drawing when the
//! box is left.
//!
//! What the words are is kept in the drawing as text, in which a reference to a place in a file
//! is a link, so that what finds places in it has the text of an element to read. The box
//! shows each of them as a chip, and an `@` typed in it asks for the files to choose from.

use std::ops::Range;
use std::rc::Rc;

use vireo_scratchpad::{
    Element, FileRef, LINE_HEIGHT, Mention, Pt, SCHEME, Shape, find_mentions, text_extent,
};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    App, Context, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke,
    ParentElement as _, Styled as _, TextAlign, WeakEntity, Window, div, point, px,
};
use vireo_ui::menu::Menu;

use super::{DrawEvent, DrawView};
use crate::scratchpad::canvas::{Align, Block, chip_in, ink_color, ui_font};
use crate::scratchpad::chip_menu::{self, ChipAction, OnAction, removal};
use crate::scratchpad::ref_field::{Ask, BLOCK_SIDE, Candidate, OnChip};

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

/// Where the box that is typed in is put.
#[derive(Clone, Copy)]
enum Anchor {
    /// Its top left corner is where the words start.
    Corner(Pt),
    /// Its middle is where the middle of the words is.
    Middle(Pt),
}

/// A chip of the words of an element, as the pointer meets it.
#[derive(Clone)]
pub(super) struct ChipUnder {
    /// The words it is in.
    pub words: Words,
    /// What it points at.
    pub reference: FileRef,
    /// Where its link is in the words, in bytes.
    pub link: Range<usize>,
}

impl DrawView {
    /// The folder of the project the drawing belongs to, which its references are kept inside of.
    pub(crate) fn home(&self) -> Option<&std::path::Path> {
        self.home.as_deref()
    }

    /// The words being typed changed: a mention that a space finished is for the window to make
    /// a chip of, and the menu for an `@` before the cursor is asked for.
    pub(super) fn words_typed(&mut self, cx: &mut Context<Self>) {
        if let Some(mention) = self.words.finished(cx) {
            let words = self.words.text(cx)[mention.range.clone()].to_owned();
            cx.emit(DrawEvent::Typed { mention, words });
        }
        if let Some(ask) = self.words.changed(cx) {
            cx.emit(DrawEvent::Ask(ask));
        }
        cx.notify();
    }

    /// Makes the mention that was typed in the words the chip for the place it names.
    pub(crate) fn link_typed(
        &mut self,
        (mention, words): (&Mention, &str),
        reference: &FileRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.words
            .link_typed((mention, words), reference, window, cx);
        cx.notify();
    }

    /// Shows the menu the window made for what the words being typed asked.
    pub(crate) fn offer(&mut self, ask: &Ask, items: Vec<Candidate>, cx: &mut Context<Self>) {
        self.words.offer(ask, items);
        cx.notify();
    }

    /// The chip under the point `local` of the canvas, pixels from its corner, in a text of the
    /// drawing or the label of a shape.
    pub(super) fn chip_under(&self, local: Pt, window: &Window, cx: &App) -> Option<ChipUnder> {
        let view = self.view();
        let color = cx.theme().foreground;
        let over = point(px(local[0]), px(local[1]));
        let canvas_at = view.to_canvas(local);
        let font = ui_font(cx);
        self.board.elements().iter().rev().find_map(|element| {
            let (words, text, at, size, align) =
                if let Shape::Text { at, text, size } = &element.shape {
                    (Words::Text(element.key), text, *at, *size, Align::Left)
                } else {
                    let extent = text_extent(&element.label, element.label_size);
                    let middle = element.middle()?;
                    let top = [middle[0], middle[1] - extent[1] / 2.0];
                    (
                        Words::Label(element.key),
                        &element.label,
                        top,
                        element.label_size,
                        Align::Center,
                    )
                };
            if !text.contains(SCHEME) {
                return None;
            }
            let (reference, link) = if element.angle == 0.0 {
                let origin = view.to_screen(at);
                let block = Block {
                    text,
                    at: point(px(origin[0]), px(origin[1])),
                    size: px(size * view.zoom),
                    align,
                    color,
                };
                chip_in(window, cx, &block, over)?
            } else {
                // Turned words are set from outlines, whose chips are where they are drawn.
                element.chip_at(font.as_deref()?, canvas_at)?
            };
            Some(ChipUnder {
                words,
                reference,
                link,
            })
        })
    }

    /// The menu of the chip under the pointer, when it is on one.
    pub(super) fn chip_menu_at(
        view: &WeakEntity<Self>,
        window: &Window,
        cx: &mut App,
    ) -> Option<Menu> {
        let entity = view.upgrade()?;
        let (chip, state) = entity.update(cx, |this, cx| {
            let chip = this.chip_under(this.local(window.mouse_position()), window, cx)?;
            let state = this.tracker.update(cx, |tracker, cx| {
                tracker.state(&chip.reference, this.home.as_deref(), cx)
            });
            Some((chip, state))
        })?;
        let view = view.clone();
        let on: OnAction = Rc::new(move |action, window, cx| {
            let _ = view.update(cx, |this, cx| this.chip_acted(&chip, action, window, cx));
        });
        Some(chip_menu::menu(&state, &on))
    }

    /// The menu of a chip in the words being typed was used: the words change, or it is for the
    /// window to do.
    fn typed_chip_acted(
        &mut self,
        (link, range): (FileRef, Range<usize>),
        action: ChipAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(action) = self.words.act((&link, range), action, window, cx) {
            cx.emit(DrawEvent::Chip { link, action });
        } else {
            if let Some(ask) = self.words.changed(cx) {
                cx.emit(DrawEvent::Ask(ask));
            }
            cx.notify();
        }
    }

    /// The menu of a chip painted on the canvas was used.
    fn chip_acted(
        &mut self,
        chip: &ChipUnder,
        action: ChipAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ChipAction::Edit => self.reopen_chip(chip, window, cx),
            ChipAction::Remove => self.remove_chip(chip, cx),
            _ => cx.emit(DrawEvent::Chip {
                link: chip.reference.clone(),
                action,
            }),
        }
    }

    /// Changes where a chip of the words points: the words are typed over, with the reference
    /// written out as it is typed, which the menu of `@` then completes.
    fn reopen_chip(&mut self, chip: &ChipUnder, window: &mut Window, cx: &mut Context<Self>) {
        match chip.words {
            Words::Text(key) => self.edit_text(key, window, cx),
            Words::Label(key) => self.edit_label(key, window, cx),
            Words::New(_) => return,
        }
        let typed = self.words.text(cx);
        let Some(link) = typed.get(chip.link.clone()) else {
            return;
        };
        self.words.rewrite(
            (chip.link.clone(), link),
            &chip.reference.mention(),
            window,
            cx,
        );
        if let Some(ask) = self.words.changed(cx) {
            cx.emit(DrawEvent::Ask(ask));
        }
        cx.notify();
    }

    /// Takes a chip out of the words of an element.
    fn remove_chip(&mut self, chip: &ChipUnder, cx: &mut Context<Self>) {
        let words = match chip.words {
            Words::Text(key) => match self.board.element(key).map(|element| &element.shape) {
                Some(Shape::Text { text, .. }) => text.clone(),
                _ => return,
            },
            Words::Label(key) => match self.board.element(key) {
                Some(element) => element.label.clone(),
                None => return,
            },
            Words::New(_) => return,
        };
        let Some(cut) = removal(&words, chip.link.clone()) else {
            return;
        };
        let mut words = words;
        words.replace_range(cut, "");
        self.put_words(chip.words, &words, cx);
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

    /// Whether the words are typed about their middle, which is where the words of a shape and
    /// the words of a text that is turned are: the box is centered there, with its lines.
    fn typed_about_middle(&self, words: Words) -> bool {
        match words {
            Words::New(_) => false,
            Words::Label(_) => true,
            Words::Text(key) => self
                .board
                .element(key)
                .is_some_and(|element| element.angle != 0.0),
        }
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
        // The lines of a label are centered, as they are on the shape, and so are those of text
        // that is turned, which is typed about its middle.
        let align = if self.typed_about_middle(words) {
            TextAlign::Center
        } else {
            TextAlign::Left
        };
        self.words.set_align(align);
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
        self.put_words(editing, &value, cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Puts `value` in the drawing as the words `editing` stands for.
    fn put_words(&mut self, editing: Words, value: &str, cx: &mut Context<Self>) {
        let kept = match editing {
            Words::New(at) => Shape::text(at, value, self.style.text_size).map(|shape| {
                let element = self.board.add(shape, &self.style);
                if !self.sticky {
                    self.tool = vireo_scratchpad::Tool::Select;
                    self.selected = vec![element.key];
                }
                self.changed(cx);
                element.key
            }),
            Words::Text(key) => {
                if value.trim().is_empty() {
                    self.board.remove(&[key]);
                    self.selected.retain(|picked| *picked != key);
                    self.changed(cx);
                    None
                } else {
                    if self.board.set_text(key, value) {
                        self.changed(cx);
                    }
                    Some(key)
                }
            }
            Words::Label(key) => {
                if self.board.set_label(key, value) {
                    self.changed(cx);
                }
                Some(key)
            }
        };
        if let Some(key) = kept
            && !find_mentions(value).is_empty()
        {
            cx.emit(DrawEvent::Mentions {
                key,
                text: value.to_owned(),
            });
        }
        cx.notify();
    }

    /// Writes `linked` over the words `typed` of the element `key`, which have chips in place
    /// of the mentions in them, unless the words changed since.
    pub(crate) fn relink(&mut self, key: u64, typed: &str, linked: &str, cx: &mut Context<Self>) {
        let Some(element) = self.board.element(key) else {
            return;
        };
        let changed = match &element.shape {
            Shape::Text { text, .. } if text == typed => self.board.set_text(key, linked),
            _ if element.label == typed => self.board.set_label(key, linked),
            _ => false,
        };
        if changed {
            self.changed(cx);
            cx.notify();
        }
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
        let (anchor, size, ink) = match editing {
            Words::New(at) => (Anchor::Corner(at), self.style.text_size, self.style.ink),
            Words::Text(key) => {
                let element = self.board.element(key)?;
                let Shape::Text { at, size, .. } = &element.shape else {
                    return None;
                };
                // Text that is turned is typed about its middle, which is what it stays turned
                // about, so the box is where the text will be and not where it was before it
                // was turned.
                let anchor = match element.frame() {
                    Some(frame) if element.angle != 0.0 => Anchor::Middle(frame.center),
                    _ => Anchor::Corner(*at),
                };
                (anchor, *size, element.ink)
            }
            Words::Label(key) => {
                let element = self.board.element(key)?;
                (
                    Anchor::Middle(element.middle()?),
                    element.label_size,
                    element.ink,
                )
            }
        };
        let font = (size * view.zoom).max(10.0);
        let extent = text_extent(&typed, size);
        let text_width = extent[0] * view.zoom;
        // The rows of what is typed, a new line that has no letters yet included.
        let rows = typed.split('\n').count().clamp(1, MOST_ROWS);
        #[allow(clippy::cast_precision_loss)]
        let height = rows as f32 * font * LINE_HEIGHT;
        let (left, top, width) = match anchor {
            Anchor::Corner(at) => {
                let local = view.to_screen(at);
                // The letters start where those of the committed text will, a side of room in.
                (
                    local[0] - BLOCK_SIDE,
                    local[1],
                    (text_width + ROOM).max(LEAST_WIDTH),
                )
            }
            Anchor::Middle(middle) => {
                let local = view.to_screen(middle);
                let width = text_width + 2.0 * BLOCK_SIDE + ROOM;
                (local[0] - width / 2.0, local[1] - height / 2.0, width)
            }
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
                        let (opening, acting) = (cx.entity().downgrade(), cx.entity().downgrade());
                        let open = move |link, _: &mut Window, cx: &mut App| {
                            let _ = opening.update(cx, |_, cx| {
                                cx.emit(DrawEvent::Chip {
                                    link,
                                    action: ChipAction::Open,
                                });
                            });
                        };
                        let act: OnChip = Rc::new(move |link, range, action, window, cx| {
                            let _ = acting.update(cx, |this, cx| {
                                this.typed_chip_acted((link, range), action, window, cx);
                            });
                        });
                        (open, act)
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
