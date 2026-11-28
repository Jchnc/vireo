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
    AnyElement, App, Context, Div, Focusable as _, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, Keystroke, ParentElement as _, Styled as _, TextAlign, WeakEntity, Window, div,
    point, px,
};
use vireo_ui::menu::Menu;
use vireo_ui::zoom::scale;

use super::bars::floating;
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
/// How high the letters are in the box that is typed in beside turned words, in pixels at a zoom
/// of one: the box does not turn, so it is set in the size of the interface and not that of the
/// canvas.
const BESIDE_LETTERS: f32 = 14.0;
/// How far the box that is typed in beside turned words is from them, in pixels.
const BESIDE_GAP: f32 = 14.0;
/// How much covering a piece that floats over the canvas, or the words themselves, weighs
/// against covering the same area of another element.
const COVER_WEIGHT: f32 = 1_000.0;
/// How near the edge of the canvas the box beside turned words may come, in pixels.
const BESIDE_EDGE: f32 = 8.0;
/// The room around the field in the box beside turned words, in pixels.
const BESIDE_PAD: f32 = 6.0;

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
    /// It is beside the box of the words, which is turned, and does not stand over them: the box
    /// is that of the words in the window, from its top left to its bottom right.
    Beside((Pt, Pt)),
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

    /// Whether the words are typed about their middle, which is where the words of a shape are:
    /// the box is centered there, with its lines.
    fn typed_about_middle(words: Words) -> bool {
        matches!(words, Words::Label(_))
    }

    /// The element whose words are being typed, as it will be when they are kept, when it is
    /// turned. A window cannot turn the box that is typed in, so the words are shown turned where
    /// they are, as they are typed, and the box is beside them.
    pub(super) fn turned_words(&self, typed: &str) -> Option<Element> {
        let (key, is_text) = match self.editing? {
            Words::New(_) => return None,
            Words::Text(key) => (key, true),
            Words::Label(key) => (key, false),
        };
        let element = self.board.element(key)?;
        let typed = if is_text {
            element.with_text(typed, element.id)
        } else {
            element.with_label(typed, element.id)
        };
        (typed.angle != 0.0).then_some(typed)
    }

    /// The box around `element` in the canvas, as it is turned: its top left corner and its
    /// bottom right, in pixels.
    fn screen_box(&self, element: &Element) -> Option<(Pt, Pt)> {
        let view = self.view();
        let corners = element.frame()?.corners().map(|p| view.to_screen(p));
        Some(
            corners
                .iter()
                .fold(([f32::MAX; 2], [f32::MIN; 2]), |(min, max), p| {
                    (
                        [min[0].min(p[0]), min[1].min(p[1])],
                        [max[0].max(p[0]), max[1].max(p[1])],
                    )
                }),
        )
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
        let align = if Self::typed_about_middle(words) {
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
    /// the label that is being typed again. Words that are turned are not stood over, so they
    /// are shown as they are typed, as `turned` has them.
    pub(super) fn hide_edited(
        &self,
        editing: &Words,
        turned: Option<&Element>,
        put: &mut impl FnMut(u64, Option<Element>),
    ) {
        let key = match editing {
            Words::New(_) => return,
            Words::Text(key) | Words::Label(key) => *key,
        };
        let Some(element) = self.board.element(key) else {
            return;
        };
        if let Some(turned) = turned {
            put(element.id, Some(turned.clone()));
        } else if matches!(editing, Words::Text(_)) {
            put(element.id, None);
        } else {
            let mut bare = (**element).clone();
            bare.label.clear();
            put(element.id, Some(bare));
        }
    }

    /// The field the words are typed in, with letters `font` pixels high in `color`.
    fn typing_field(&self, font: f32, color: Hsla, cx: &mut Context<Self>) -> Div {
        div()
            .text_size(px(font))
            .text_color(color)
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
            }))
    }

    /// The box that is typed in, at the place the words will have on the canvas, or beside them
    /// when they are turned.
    pub(super) fn render_words_box(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let editing = self.editing?;
        let theme = cx.theme().clone();
        let view = self.view();
        let typed = self.words.text(cx);
        let turned = self.turned_words(&typed);
        let beside = || {
            turned
                .as_ref()
                .and_then(|element| self.screen_box(element))
                .map(Anchor::Beside)
        };
        let (anchor, size, ink) = match editing {
            Words::New(at) => (Anchor::Corner(at), self.style.text_size, self.style.ink),
            Words::Text(key) => {
                let element = self.board.element(key)?;
                let Shape::Text { at, size, .. } = &element.shape else {
                    return None;
                };
                (beside().unwrap_or(Anchor::Corner(*at)), *size, element.ink)
            }
            Words::Label(key) => {
                let element = self.board.element(key)?;
                (
                    beside().unwrap_or(Anchor::Middle(element.middle()?)),
                    element.label_size,
                    element.ink,
                )
            }
        };
        let font = match anchor {
            Anchor::Beside(_) => scale(BESIDE_LETTERS),
            _ => (size * view.zoom).max(10.0),
        };
        let text_width = text_extent(&typed, font)[0];
        // The rows of what is typed, a new line that has no letters yet included.
        let rows = typed.split('\n').count().clamp(1, MOST_ROWS);
        #[allow(clippy::cast_precision_loss)]
        let height = rows as f32 * font * LINE_HEIGHT;
        let field = self.typing_field(font, ink_color(ink, &theme), cx);
        let underlined = |field: Div, left: f32, top: f32, width: f32| -> AnyElement {
            field
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .border_b_1()
                .border_color(theme.primary)
                .into_any_element()
        };
        Some(match anchor {
            Anchor::Corner(at) => {
                let local = view.to_screen(at);
                // The letters start where those of the committed text will, a side of room in.
                underlined(
                    field,
                    local[0] - BLOCK_SIDE,
                    local[1],
                    (text_width + ROOM).max(LEAST_WIDTH),
                )
            }
            Anchor::Middle(middle) => {
                let local = view.to_screen(middle);
                let width = text_width + 2.0 * BLOCK_SIDE + ROOM;
                underlined(
                    field,
                    local[0] - width / 2.0,
                    local[1] - height / 2.0,
                    width,
                )
            }
            Anchor::Beside(words) => {
                let width = (text_width + 2.0 * BLOCK_SIDE + ROOM).max(LEAST_WIDTH);
                let card = (width + 2.0 * BESIDE_PAD, height + 2.0 * BESIDE_PAD);
                let origin = self.bounds.get().origin;
                let chrome = self.chrome.rects(origin);
                let others = self.boxes_but(editing);
                let at = beside_box(
                    words,
                    card,
                    self.canvas_size(),
                    &Crowd {
                        chrome: &chrome,
                        others: &others,
                    },
                );
                floating(&theme)
                    .absolute()
                    .left(px(at[0]))
                    .top(px(at[1]))
                    .p(px(BESIDE_PAD))
                    .child(field.w(px(width)).h(px(height)))
                    .into_any_element()
            }
        })
    }
}

/// A box on the canvas, from its top left corner to its bottom right, in pixels.
type Rect = (Pt, Pt);

/// What is on the canvas around the words that are typed beside.
struct Crowd<'a> {
    /// The pieces that float over the canvas: the tools, undo and redo, the zoom, the settings.
    chrome: &'a [Rect],
    /// The other elements of the drawing.
    others: &'a [Rect],
}

impl DrawView {
    /// The boxes of the elements other than `editing`, in the window.
    fn boxes_but(&self, editing: Words) -> Vec<Rect> {
        let view = self.view();
        let edited = match editing {
            Words::New(_) => None,
            Words::Text(key) | Words::Label(key) => Some(key),
        };
        self.board
            .elements()
            .iter()
            .filter(|element| Some(element.key) != edited)
            .map(|element| {
                let (min, max) = element.bounds();
                (view.to_screen(min), view.to_screen(max))
            })
            .collect()
    }
}

/// How much of `a` is under `b`, in square pixels.
fn covered(a: Rect, b: Rect) -> f32 {
    let width = a.1[0].min(b.1[0]) - a.0[0].max(b.0[0]);
    let height = a.1[1].min(b.1[1]) - a.0[1].max(b.0[1]);
    width.max(0.0) * height.max(0.0)
}

/// Where a box `size` big goes beside the box `words`, which it is typed for, in a canvas of
/// the size `canvas`: its middle under them and a gap from them, which is where it stays unless
/// that hides more than another side does, above them, or right or left of them. What the box
/// covers weighs by its area; the words and the pieces that float over the canvas weigh far
/// more than the other elements, and the sides are tried in that order, so that a tie goes to
/// the first. It is kept a little way in from the edges of the canvas. Its top left corner.
fn beside_box(words: Rect, size: (f32, f32), canvas: Pt, crowd: &Crowd) -> Pt {
    let (width, height) = size;
    let middle = f32::midpoint(words.0[0], words.1[0]);
    let centered = f32::midpoint(words.0[1], words.1[1]) - height / 2.0;
    let sides = [
        [middle - width / 2.0, words.1[1] + BESIDE_GAP],
        [middle - width / 2.0, words.0[1] - BESIDE_GAP - height],
        [words.1[0] + BESIDE_GAP, centered],
        [words.0[0] - BESIDE_GAP - width, centered],
    ];
    let mut best: Option<(f32, Pt)> = None;
    for side in sides {
        let at = [
            side[0]
                .min(canvas[0] - width - BESIDE_EDGE)
                .max(BESIDE_EDGE),
            side[1]
                .min(canvas[1] - height - BESIDE_EDGE)
                .max(BESIDE_EDGE),
        ];
        let card = (at, [at[0] + width, at[1] + height]);
        let heavy = crowd
            .chrome
            .iter()
            .chain([&words])
            .map(|rect| covered(card, *rect))
            .sum::<f32>();
        let light = crowd
            .others
            .iter()
            .map(|rect| covered(card, *rect))
            .sum::<f32>();
        let cost = heavy * COVER_WEIGHT + light;
        if best.is_none_or(|(least, _)| cost < least) {
            best = Some((cost, at));
        }
    }
    best.map_or([BESIDE_EDGE; 2], |(_, at)| at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Pt = [800.0, 600.0];
    const EMPTY: Crowd = Crowd {
        chrome: &[],
        others: &[],
    };

    #[test]
    fn a_box_goes_under_the_words_centered_on_them() {
        let at = beside_box(
            ([300.0, 100.0], [500.0, 160.0]),
            (200.0, 40.0),
            CANVAS,
            &EMPTY,
        );
        assert_eq!(at, [300.0, 160.0 + BESIDE_GAP]);
    }

    #[test]
    fn a_box_that_does_not_fit_under_the_words_goes_above_them() {
        let at = beside_box(
            ([300.0, 500.0], [500.0, 560.0]),
            (200.0, 40.0),
            CANVAS,
            &EMPTY,
        );
        assert_eq!(at, [300.0, 500.0 - BESIDE_GAP - 40.0]);
    }

    #[test]
    fn a_box_is_kept_inside_the_canvas() {
        let at = beside_box(
            ([-100.0, 100.0], [20.0, 160.0]),
            (200.0, 40.0),
            CANVAS,
            &EMPTY,
        );
        assert!((at[0] - BESIDE_EDGE).abs() < f32::EPSILON, "{at:?}");
        let at = beside_box(
            ([700.0, 100.0], [900.0, 160.0]),
            (200.0, 40.0),
            CANVAS,
            &EMPTY,
        );
        assert!(
            (at[0] - (800.0 - 200.0 - BESIDE_EDGE)).abs() < f32::EPSILON,
            "{at:?}"
        );
        // Words above the canvas, with no room above them, still leave the box in view.
        let at = beside_box(
            ([300.0, -300.0], [500.0, -200.0]),
            (200.0, 40.0),
            CANVAS,
            &EMPTY,
        );
        assert!(at[1] >= BESIDE_EDGE, "{at:?}");
    }

    #[test]
    fn a_box_keeps_off_the_zoom_and_the_other_pieces_that_float() {
        // Words low in the canvas, right of the middle: under them is the zoom, at the corner.
        let words = ([560.0, 500.0], [700.0, 545.0]);
        let zoom = ([660.0, 548.0], [788.0, 588.0]);
        let crowd = Crowd {
            chrome: &[zoom],
            others: &[],
        };
        let at = beside_box(words, (200.0, 40.0), CANVAS, &crowd);
        let card = (at, [at[0] + 200.0, at[1] + 40.0]);
        assert!(covered(card, zoom) < f32::EPSILON, "{at:?}");
        assert!(covered(card, words) < f32::EPSILON, "{at:?}");
    }

    #[test]
    fn a_box_goes_to_the_side_with_less_of_the_drawing_under_it() {
        let words = ([300.0, 100.0], [500.0, 160.0]);
        // A shape right under the words: the box goes above them.
        let under = [([280.0, 170.0], [520.0, 260.0])];
        let crowd = Crowd {
            chrome: &[],
            others: &under,
        };
        let at = beside_box(words, (200.0, 40.0), CANVAS, &crowd);
        assert!(
            (at[1] - (100.0 - BESIDE_GAP - 40.0)).abs() < f32::EPSILON,
            "{at:?}"
        );
        // Shapes under and over them, and room to the right: it goes beside them.
        let around = [
            ([280.0, 170.0], [520.0, 260.0]),
            ([280.0, 0.0], [520.0, 90.0]),
        ];
        let crowd = Crowd {
            chrome: &[],
            others: &around,
        };
        let at = beside_box(words, (200.0, 40.0), CANVAS, &crowd);
        assert!(
            (at[0] - (500.0 + BESIDE_GAP)).abs() < f32::EPSILON,
            "{at:?}"
        );
        // Nothing to choose by: the box stays under the words.
        let all = [([0.0, 0.0], [800.0, 600.0])];
        let crowd = Crowd {
            chrome: &[],
            others: &all,
        };
        let at = beside_box(words, (200.0, 40.0), CANVAS, &crowd);
        assert_eq!(at, [300.0, 160.0 + BESIDE_GAP]);
    }
}
