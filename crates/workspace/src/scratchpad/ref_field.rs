//! A field whose references to files are chips: the todos of a list, which are one line each,
//! and the text of a drawing, which may have several. What it holds is the same plain text as a note, with each reference a Markdown link
//! (see `vireo_scratchpad::FileRef`), which the field draws as one small label that is edited as
//! one character. Typing `@` asks for a file, and the `:` that follows it for a line; the menu
//! that answers is the one the editor shows in a note, drawn under the field.

use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vireo_scratchpad::{FileRef, Mention, find_links, finished_mention};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{
    InlineToken, InlineTokenClickEvent, InlineTokenContext, Input, InputContent, InputState,
    Textarea, TextareaState,
};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, Size};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, ElementId, Entity, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, TextAlign, Window, canvas, div, px,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::Menu;
use vireo_ui::overlay::overlay;
use vireo_ui::placement::{Place, placed};
use vireo_ui::surface::{Surface, popover};
use vireo_ui::zoom::zoomed;

use super::chip::chip;
use super::chip_menu::{self, ChipAction, OnAction, removal};
use super::refs::{Asking, Mentioning, mentioning};
use super::tracker::{RefTracker, State};
use crate::file_icons;

/// How wide the menu under the field is, at a zoom of one.
const MENU_WIDTH: f32 = 420.0;
/// How tall a row of the menu is, at a zoom of one.
const ROW_HEIGHT: f32 = 24.0;
/// How many rows the menu shows before it scrolls.
const MENU_ROWS: usize = 8;
/// How long after an entry was taken the Enter that took it is still told apart.
const TAKEN_FOR: Duration = Duration::from_millis(250);

/// What an entry of the menu stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CandidateKind {
    /// A file, or all of one.
    File,
    /// A line of a file.
    Line,
}

/// One entry of the menu that answers an `@`: the place it would make.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    /// The name of the file, or the number of the line.
    pub label: String,
    /// Where the file is, or what the line says.
    pub detail: Option<String>,
    pub kind: CandidateKind,
    /// The place, which is what the text keeps.
    pub place: FileRef,
}

/// What the field wants answered: the menu for `asking`, to replace `replace` of the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub asking: Asking,
    pub replace: Range<usize>,
}

/// The menu on show.
struct Offer {
    items: Vec<Candidate>,
    selected: usize,
    replace: Range<usize>,
}

/// The text with the references in it as the chips an input draws, which keep the words of
/// their links.
pub(crate) fn content_of(text: &str) -> InputContent {
    let mut content = InputContent::new(text.to_owned());
    for found in find_links(text) {
        let token = InlineToken::new(found.reference.uri(), text[found.range.clone()].to_owned())
            .with_label(found.reference.label());
        if let Ok(next) = content.clone().with_token(found.range, token) {
            content = next;
        }
    }
    content
}

/// What a field is told when an item of the menu of one of its chips is chosen: the reference of
/// the chip, where its link is in the text, and what was chosen.
pub(crate) type OnChip = Rc<dyn Fn(FileRef, Range<usize>, ChipAction, &mut Window, &mut App)>;

/// An input a [`RefField`] is made of: one of a line, or one of several.
pub(crate) trait FieldState: Focusable + Sized + 'static {
    /// The text of the input.
    fn text(&self) -> String;
    /// Where the cursor is, as a byte of the text.
    fn cursor_at(&self) -> usize;
    /// Replaces the text, with its chips.
    fn set_content(&mut self, content: InputContent, window: &mut Window, cx: &mut Context<Self>);
    /// Makes the chips of the text the ones of `content`, which has the same text.
    fn set_chips(&mut self, content: InputContent, cx: &mut Context<Self>);
    /// Writes `text` over `range` of the text, if it holds `link` there, with the cursor after
    /// it, in the focused input.
    fn rewrite_link(
        &mut self,
        place: (Range<usize>, &str),
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// Puts the cursor at byte `at` of the text.
    fn move_cursor(&mut self, at: usize, cx: &mut Context<Self>);
    /// Replaces `range` of the text with a chip.
    fn put_chip(
        &mut self,
        range: Range<usize>,
        token: InlineToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    /// The input, drawn with its text `text_size` high in lines `line_height` tall when that is
    /// given, `chip` drawing each chip and `open` told of the click on one.
    fn widget(
        state: &Entity<Self>,
        sizes: (Pixels, Option<Pixels>),
        align: TextAlign,
        chip: impl Fn(&InlineTokenContext, &mut Window, &mut App) -> AnyElement + 'static,
        open: impl Fn(&InlineTokenClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement;
}

macro_rules! field_state {
    ($state:ty, $widget:ident, $size:expr) => {
        impl FieldState for $state {
            fn text(&self) -> String {
                self.value().to_string()
            }

            fn cursor_at(&self) -> usize {
                self.cursor()
            }

            fn set_content(
                &mut self,
                content: InputContent,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                self.set_value(content, window, cx);
            }

            fn set_chips(&mut self, content: InputContent, cx: &mut Context<Self>) {
                let _ = self.set_tokens(content, cx);
            }

            fn rewrite_link(
                &mut self,
                (range, link): (Range<usize>, &str),
                text: &str,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                if self.value().get(range.clone()) != Some(link) {
                    return;
                }
                self.set_selected_range(range, cx);
                self.replace(text.to_owned(), window, cx);
                self.focus(window, cx);
            }

            fn move_cursor(&mut self, at: usize, cx: &mut Context<Self>) {
                self.set_selected_range(at..at, cx);
            }

            fn put_chip(
                &mut self,
                range: Range<usize>,
                token: InlineToken,
                window: &mut Window,
                cx: &mut Context<Self>,
            ) {
                let _ = self.replace_range_with_token(range, token, window, cx);
            }

            fn widget(
                state: &Entity<Self>,
                (text_size, line_height): (Pixels, Option<Pixels>),
                align: TextAlign,
                chip: impl Fn(&InlineTokenContext, &mut Window, &mut App) -> AnyElement + 'static,
                open: impl Fn(&InlineTokenClickEvent, &mut Window, &mut App) + 'static,
            ) -> AnyElement {
                $widget::new(state)
                    .with_size($size)
                    .appearance(false)
                    .px(px(0.0))
                    .py(px(0.0))
                    .size_full()
                    .text_size(text_size)
                    .when_some(line_height, |widget, height| widget.line_height(height))
                    .when(
                        align == TextAlign::Center,
                        vireo_ui::gpui::Styled::text_center,
                    )
                    .token(chip)
                    .on_token_click(open)
                    .into_any_element()
            }
        }
    };
}

field_state!(InputState, Input, Size::Small);
// Lines of text have no room around them but the sides, which the canvas allows for.
field_state!(TextareaState, Textarea, Size::XSmall);

/// How much room a block of lines has at each side, in pixels: what [`TextareaState`] pads by.
pub(crate) const BLOCK_SIDE: f32 = 4.0;

/// An input with references for chips and the menu that completes them.
pub(crate) struct RefField<S: FieldState = InputState> {
    input: Entity<S>,
    offer: Option<Offer>,
    /// When an entry of the menu was last taken with the keyboard: the key goes on to the input,
    /// whose Enter would then finish the text as well.
    taken_at: Option<Instant>,
    /// Where the field is drawn, which the menu hangs from.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// How tall a line is as a multiple of the letters, when it is not the input's own.
    line_height: Option<f32>,
    /// Whether the chips are drawn in proportion to the letters, as the canvas draws them.
    fitted: bool,
    /// How the lines sit in the width of the field.
    align: TextAlign,
    /// Whether the menu of one of its chips is open, which has the focus while it is.
    menu_open: Rc<Cell<bool>>,
    /// The text as it was when the edit before the last one was done, to tell what was typed.
    seen: String,
}

impl<S: FieldState> RefField<S> {
    pub(crate) fn new(input: Entity<S>) -> Self {
        Self {
            input,
            offer: None,
            taken_at: None,
            bounds: Rc::default(),
            line_height: None,
            fitted: false,
            align: TextAlign::Left,
            menu_open: Rc::default(),
            seen: String::new(),
        }
    }

    /// Whether the focus leaving the field is the end of what is typed in it. It is not while
    /// the menu of one of its chips is open: the menu takes the focus, and gives it back when
    /// it closes.
    pub(crate) fn blur_ends_typing(&self) -> bool {
        !self.menu_open.get()
    }

    /// The field has the focus again, as it does when the menu of a chip closes.
    pub(crate) fn focused_again(&self) {
        self.menu_open.set(false);
    }

    /// What the menu of the chip `reference`, whose link is at `range` of the text, does to the
    /// words themselves: the reference is written out as it is typed, which the menu of `@`
    /// then completes, or taken away. What it does elsewhere is the surface's to do, so the
    /// action is given back.
    pub(crate) fn act(
        &self,
        (reference, range): (&FileRef, Range<usize>),
        action: ChipAction,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<ChipAction> {
        let text = self.text(cx);
        let cut = match action {
            ChipAction::Edit => range.clone(),
            ChipAction::Remove => removal(&text, range.clone())?,
            _ => return Some(action),
        };
        let words = text.get(cut.clone())?;
        let replacement = if action == ChipAction::Edit {
            reference.mention()
        } else {
            String::new()
        };
        self.rewrite((cut.clone(), words), &replacement, window, cx);
        None
    }

    /// The field with its chips drawn as the canvas draws them, in proportion to its letters.
    #[must_use]
    pub(crate) fn fitted(mut self) -> Self {
        self.fitted = true;
        self
    }

    /// The field with its lines `factor` times as tall as its letters.
    #[must_use]
    pub(crate) fn lined(mut self, factor: f32) -> Self {
        self.line_height = Some(factor);
        self
    }

    pub(crate) fn input(&self) -> &Entity<S> {
        &self.input
    }

    /// The text of the field, with its references as the links they are kept as.
    pub(crate) fn text(&self, cx: &App) -> String {
        self.input.read(cx).text()
    }

    /// Sets how the lines of the field sit in its width.
    pub(crate) fn set_align(&mut self, align: TextAlign) {
        self.align = align;
    }

    /// Puts `text` in the field, its references as chips.
    pub(crate) fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut App) {
        self.offer = None;
        text.clone_into(&mut self.seen);
        self.input.update(cx, |input, cx| {
            input.set_content(content_of(text), window, cx);
        });
    }

    /// The mention that the last edit finished, when it was a space, or a line break, typed
    /// right after one: it is the window's to answer with [`Self::link_typed`] when it names a
    /// file.
    pub(crate) fn finished(&mut self, cx: &App) -> Option<Mention> {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.text(), input.cursor_at())
        };
        let seen = std::mem::replace(&mut self.seen, text.clone());
        finished_mention(&seen, &text, cursor)
    }

    /// Makes the `mention`, which was typed in the field as `words`, the chip for `reference`,
    /// if the field still holds it there. The cursor stays after the space that finished it, and
    /// undo gives the words back.
    pub(crate) fn link_typed(
        &self,
        (mention, words): (&Mention, &str),
        reference: &FileRef,
        window: &mut Window,
        cx: &mut App,
    ) {
        let link = reference.markdown();
        let token = InlineToken::new(reference.uri(), link.clone()).with_label(reference.label());
        let range = mention.range.clone();
        self.input.update(cx, |input, cx| {
            if input.text().get(range.clone()) != Some(words) {
                return;
            }
            let cursor = input.cursor_at();
            input.put_chip(range.clone(), token, window, cx);
            if cursor >= range.end {
                input.move_cursor(cursor - range.len() + link.len(), cx);
            }
        });
    }

    /// The text changed: the references in it are chips again, and what is being asked after an
    /// `@` before the cursor, if anything, is returned.
    pub(crate) fn changed(&mut self, cx: &mut App) -> Option<Ask> {
        let asked = self.input.update(cx, |input, cx| {
            let text = input.text();
            // Chips the edit left, or made out of words that were typed.
            input.set_chips(content_of(&text), cx);
            let cursor = input.cursor_at().min(text.len());
            // A mention is typed within a line.
            let before = text.get(..cursor)?;
            let start = before.rfind('\n').map_or(0, |newline| newline + 1);
            let Mentioning { at, asking } = mentioning(&before[start..])?;
            Some(Ask {
                asking,
                replace: start + at..cursor,
            })
        });
        if asked.is_none() {
            self.offer = None;
        }
        asked
    }

    /// Shows the menu for what was asked.
    pub(crate) fn offer(&mut self, ask: &Ask, items: Vec<Candidate>) {
        self.offer = (!items.is_empty()).then(|| Offer {
            items,
            selected: 0,
            replace: ask.replace.clone(),
        });
    }

    /// Closes the menu, and whether it was on show.
    pub(crate) fn dismiss(&mut self) -> bool {
        self.offer.take().is_some()
    }

    /// What the keyboard does while the menu is on show: the arrows move through it, Enter and
    /// Tab take the entry, Escape closes it. Whether the key was one of them, which the view is to draw again for.
    pub(crate) fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
        self.keystroke(&event.keystroke, window, cx)
    }

    /// What [`Self::key`] does for a keystroke, for one that is taken before the input has it.
    pub(crate) fn keystroke(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(offer) = &mut self.offer else {
            return false;
        };
        if keystroke.modifiers.modified() {
            return false;
        }
        let count = offer.items.len();
        match keystroke.key.as_str() {
            "down" => offer.selected = (offer.selected + 1) % count,
            "up" => offer.selected = (offer.selected + count - 1) % count,
            "enter" | "tab" => {
                let at = offer.selected;
                self.pick(at, window, cx);
            }
            "escape" => self.offer = None,
            _ => return false,
        }
        true
    }

    /// Whether an entry of the menu was taken a moment ago, in which case the Enter that took it
    /// is not the Enter that finishes the text.
    pub(crate) fn just_taken(&mut self) -> bool {
        self.taken_at
            .take()
            .is_some_and(|at| at.elapsed() < TAKEN_FOR)
    }

    /// Takes the entry `index` of the menu: the words typed are replaced by the chip.
    pub(crate) fn pick(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let Some(offer) = self.offer.take() else {
            return;
        };
        self.taken_at = Some(Instant::now());
        let Some(candidate) = offer.items.get(index) else {
            return;
        };
        let token = InlineToken::new(candidate.place.uri(), candidate.place.markdown())
            .with_label(candidate.place.label());
        let range = offer.replace;
        self.input.update(cx, |input, cx| {
            input.put_chip(range, token, window, cx);
        });
    }

    /// Writes `text` over `range` of the field, if it holds the link `link` there, and leaves
    /// the cursor after it in the focused field. With the words of a reference for `text`, it
    /// is what the menu of an `@` completes.
    pub(crate) fn rewrite(
        &self,
        (range, link): (Range<usize>, &str),
        text: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.input.update(cx, |input, cx| {
            input.rewrite_link((range, link), text, window, cx);
        });
    }

    /// The field, with its references drawn as chips whose state `tracker` knows and which
    /// `open` is told of when one is clicked, and the menu hung under it. `home` is the folder
    /// of the project the references are kept inside of.
    pub(crate) fn render(
        &self,
        id: impl Into<ElementId>,
        (tracker, home): (&Entity<RefTracker>, Option<PathBuf>),
        text_size: Pixels,
        (open, act): (impl Fn(FileRef, &mut Window, &mut App) + 'static, OnChip),
        pick: impl Fn(usize, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        let id = id.into();
        let tracker = tracker.clone();
        let fitted = self.fitted;
        let measured = Rc::clone(&self.bounds);
        let (menu_open, focus) = (
            Rc::clone(&self.menu_open),
            self.input.read(cx).focus_handle(cx),
        );
        let input = S::widget(
            &self.input,
            (text_size, self.line_height.map(|factor| text_size * factor)),
            self.align,
            move |token, _, cx| {
                let reference = FileRef::from_uri(token.token().id())
                    .unwrap_or_else(|| FileRef::new(None, token.token().label(), None, ""));
                let state = tracker.update(cx, |tracker, cx| {
                    tracker.state(&reference, home.as_deref(), cx)
                });
                let menu = chip_menu_of(&reference, token.range(), &state, &act);
                let (menu_open, focus) = (Rc::clone(&menu_open), focus.clone());
                let chip = chip(("ref-token", token.range().start), &reference, state).menu(
                    move |window, cx| {
                        // The menu takes the focus from the field, which is still being typed in.
                        menu_open.set(focus.is_focused(window));
                        menu(cx)
                    },
                );
                if fitted { chip.fitted(text_size) } else { chip }.into_any_element()
            },
            move |event: &InlineTokenClickEvent, window, cx| {
                if let Some(reference) = FileRef::from_uri(event.token().id()) {
                    open(reference, window, cx);
                }
            },
        );
        div()
            .id(id)
            .relative()
            .size_full()
            .child(input)
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .children(self.menu(pick, text_size, cx))
            .into_any_element()
    }

    /// The part of the field down to the line the cursor is on, which the menu hangs under: in
    /// text of several lines the menu of a mention is under the line it is typed in, not under
    /// the lines that follow it. A field whose lines are not measured has the whole of it.
    fn above_menu(&self, text_size: Pixels, cx: &App) -> Bounds<Pixels> {
        let mut bounds = self.bounds.get();
        if let Some(factor) = self.line_height {
            let typed = self.input.read(cx);
            let lines = lines_through(&typed.text(), typed.cursor_at());
            #[expect(clippy::cast_precision_loss, reason = "a handful of lines")]
            let through = text_size * (factor * lines as f32);
            bounds.size.height = bounds.size.height.min(through);
        }
        bounds
    }

    /// The menu under the field.
    fn menu(
        &self,
        pick: impl Fn(usize, &mut Window, &mut App) + 'static,
        text_size: Pixels,
        cx: &App,
    ) -> Option<AnyElement> {
        let offer = self.offer.as_ref()?;
        let theme = cx.theme().clone();
        let pick = Rc::new(pick);
        let rows = offer.items.iter().enumerate().map(|(index, item)| {
            let (icon, tint) = match item.kind {
                CandidateKind::File => {
                    let icon = file_icons::of_name(&item.label, IconName::File, cx);
                    (icon.glyph(), icon.color(cx))
                }
                CandidateKind::Line => (Icon::new(IconName::TextAlignStart), None),
            };
            let pick = Rc::clone(&pick);
            ListRow::new(("ref-offer", index))
                .w_full()
                .selected(index == offer.selected)
                .icon(icon)
                .when_some(tint, ListRow::icon_color)
                .label(item.label.clone())
                .when_some(item.detail.clone(), |row, detail| {
                    row.detail(detail).detail_end()
                })
                .on_click(move |_: &ClickEvent, window, cx| pick(index, window, cx))
                .into_any_element()
        });
        let height = offer.items.len().min(MENU_ROWS);
        #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
        let height = height as f32 * ROW_HEIGHT + 8.0;
        Some(
            overlay(
                placed(Place::dropdown(self.above_menu(text_size, cx))),
                popover(
                    div()
                        .id("ref-offer")
                        .occlude()
                        // A press on the menu leaves the focus in the field.
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .w(zoomed(MENU_WIDTH))
                        .max_h(zoomed(height))
                        .overflow_y_scroll()
                        .p_1()
                        .text_size(zoomed(13.0)),
                    &theme,
                    Surface::Large,
                )
                .children(rows),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// The menu of a chip typed in a field, made when it opens: its items tell the field.
fn chip_menu_of(
    reference: &FileRef,
    range: Range<usize>,
    state: &State,
    act: &OnChip,
) -> impl Fn(&mut App) -> Menu + use<> {
    let (reference, state, act) = (reference.clone(), state.clone(), Rc::clone(act));
    move |_| {
        let (reference, range, act) = (reference.clone(), range.clone(), Rc::clone(&act));
        let on: OnAction = Rc::new(move |action, window, cx| {
            act(reference.clone(), range.clone(), action, window, cx);
        });
        chip_menu::menu(&state, &on)
    }
}

/// How many lines of `text` there are down to the one that holds the byte `cursor`.
fn lines_through(text: &str, cursor: usize) -> usize {
    text.get(..cursor).unwrap_or(text).matches('\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_hangs_under_the_line_the_cursor_is_on() {
        assert_eq!(lines_through("", 0), 1);
        assert_eq!(lines_through("one @ma", 7), 1);
        assert_eq!(lines_through("one\ntwo @ma\nthree", 11), 2);
        // The cursor at the start of a line already is on it.
        assert_eq!(lines_through("one\ntwo", 4), 2);
        // A cursor past the end, or inside a letter, counts every line there is.
        assert_eq!(lines_through("a\nb", 9), 2);
        assert_eq!(lines_through("a\nÉ", 3), 2);
    }

    #[test]
    fn the_references_of_a_text_are_its_chips() {
        let place = FileRef::new(None, "src/main.rs", Some(7), "let a = 1;");
        let text = format!("fix {} now", place.markdown());
        let content = content_of(&text);
        assert_eq!(content.text().as_ref(), text);
        let [span] = content.tokens() else {
            panic!("one chip");
        };
        assert_eq!(&text[span.range()], place.markdown());
        assert_eq!(span.token().label().as_ref(), "main.rs:7");
        assert_eq!(
            FileRef::from_uri(span.token().id()),
            Some(place),
            "the chip knows its place"
        );
    }

    #[test]
    fn a_text_with_no_reference_has_no_chip() {
        assert_eq!(content_of("just words, with an @mention").tokens(), []);
    }
}
