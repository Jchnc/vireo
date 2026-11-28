//! A row of titles in the title bar, each opening a menu below it.
//!
//! The bar behaves as the menu bar of a native window does: a click opens a
//! menu, and the pointer moving to another title while one is open switches to
//! it; Left and Right do the same from the keyboard. Alt, pressed and let go
//! on its own, hands the keys to the bar with the first title lit and the
//! mnemonic letters underlined, and Alt with a mnemonic letter (Alt+F) opens
//! that menu at once, unless the keymap has a binding for the keys where the
//! focus is.
//!
//! In [`Layout::Compact`] the titles shrink to one button that opens the same
//! menus as a cascade, and [`Layout::Hidden`] draws nothing until Alt asks for
//! the bar.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Bounds, Context, DismissEvent, Div, ElementId, Entity, FocusHandle,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyDownEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels, Point, Render,
    SharedString, Stateful, Styled as _, Subscription, Window, div, px,
};

use super::item::Side;
use super::trigger::overlay_of;
use super::view::MenuView;
use super::{BAR_CONTEXT, BarExit, BarNext, BarOpen, BarPrevious, Menu, MenuItem};
use crate::measure::probe;
use crate::placement::Place;
use crate::tip;
use crate::zoom::{crisp, zoomed};

/// Height of a title, which fits in the title bar with room around it.
const HEIGHT: f32 = 26.0;
const TEXT_SIZE: f32 = 12.5;
const ICON_SIZE: f32 = 15.0;
const PADDING: f32 = 9.0;
const RADIUS: f32 = 6.0;

/// Fills the menu of one title, as of when the menu opens.
pub type Build = Rc<dyn Fn(Menu) -> Menu>;

/// Gives the menus of the bar, in the order of its titles, each time one is
/// about to open, so that they show how things stand then.
type Source = Rc<dyn Fn(&mut Window, &mut App) -> Vec<Build>>;

/// How a menu bar is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Layout {
    /// Every title in a row.
    #[default]
    Full,
    /// One button that opens the titles as a cascade.
    Compact,
    /// Nothing, until Alt brings the bar up.
    Hidden,
}

/// A name in the bar, with the letter that opens it from the keyboard.
#[derive(Debug, Clone)]
pub struct Title {
    label: SharedString,
    mnemonic: Option<char>,
}

impl Title {
    /// A title that reads `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            mnemonic: None,
        }
    }

    /// Opens the title with Alt and `mnemonic`, which is underlined in the label while Alt is
    /// down.
    #[must_use]
    pub fn mnemonic(mut self, mnemonic: char) -> Self {
        self.mnemonic = Some(mnemonic.to_ascii_lowercase());
        self
    }

    /// Where the underlined letter of the label starts and what it is.
    fn marked(&self) -> Option<(usize, char)> {
        let mnemonic = self.mnemonic?;
        self.label
            .char_indices()
            .find(|(_, ch)| ch.to_ascii_lowercase() == mnemonic)
    }
}

/// Where Alt stands: pressed on its own and nothing since, or used with
/// something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alt {
    Idle,
    /// Pressed alone: letting go now hands the keys to the bar.
    Held,
    /// Pressed with another key, so that letting go means nothing.
    Used,
}

/// The menu a bar has open.
struct Open {
    /// The title it belongs to; none for the cascade of the compact layout.
    index: Option<usize>,
    view: Entity<MenuView>,
    _dismissed: Subscription,
}

/// The menu bar of a window.
pub struct MenuBar {
    titles: Vec<Title>,
    source: Source,
    layout: Layout,
    open: Option<Open>,
    /// Whether the bar has the keys, after Alt: titles are underlined and one is lit.
    keyboard: bool,
    /// The title lit while the bar has the keys.
    highlight: usize,
    alt: Alt,
    /// Where each title was last drawn.
    frames: Vec<Rc<Cell<Bounds<Pixels>>>>,
    /// Where the button of the compact layout was last drawn.
    button: Rc<Cell<Bounds<Pixels>>>,
    /// What had the focus before the bar took it, which gets it back afterwards.
    restore: Option<FocusHandle>,
    /// Gets the focus back when nothing had it before the bar took it.
    home: FocusHandle,
    focus: FocusHandle,
    _blur: Subscription,
}

impl MenuBar {
    /// A bar of `titles`, whose menus `source` gives, one for each title in order, when a menu
    /// opens. `home` is where the focus goes back to when nothing had it before the bar did.
    pub fn new(
        titles: Vec<Title>,
        source: impl Fn(&mut Window, &mut App) -> Vec<Build> + 'static,
        home: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |this, _, cx| {
            // The focus moved on of its own, by a click elsewhere.
            if this.open.is_none() && this.keyboard {
                this.keyboard = false;
                this.restore = None;
                cx.notify();
            }
        });
        Self {
            frames: titles.iter().map(|_| Rc::default()).collect(),
            titles,
            source: Rc::new(source),
            layout: Layout::default(),
            open: None,
            keyboard: false,
            highlight: 0,
            alt: Alt::Idle,
            button: Rc::default(),
            restore: None,
            home,
            focus,
            _blur: blur,
        }
    }

    /// How the bar is drawn.
    pub fn set_layout(&mut self, layout: Layout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            cx.notify();
        }
    }

    /// Whether the bar has something to show even in the hidden layout: a menu is open, or Alt
    /// has handed it the keys.
    pub fn is_engaged(&self) -> bool {
        self.open.is_some() || self.keyboard
    }

    /// Follows the modifier keys: Alt pressed and let go on its own hands the keys to the bar,
    /// or takes them back. Called for the window's modifier changes.
    pub fn modifiers_changed(
        &mut self,
        event: &ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.modifiers;
        let alone = modifiers.alt
            && !modifiers.control
            && !modifiers.shift
            && !modifiers.platform
            && !modifiers.function;
        let before = self.alt;
        self.alt = match (before, modifiers.alt) {
            (Alt::Idle | Alt::Held, true) if alone => Alt::Held,
            (_, true) => Alt::Used,
            (Alt::Held, false) => {
                // Later, as the window being updated may be what builds the menus.
                cx.defer_in(window, Self::toggle_keys);
                Alt::Idle
            }
            (_, false) => Alt::Idle,
        };
        if (before == Alt::Held) != (self.alt == Alt::Held) {
            cx.notify();
        }
    }

    /// Notes that Alt held down is used for something else than a tap, such as a drag with it,
    /// so that letting go of it does not hand the keys to the bar.
    pub fn use_alt(&mut self, cx: &mut Context<Self>) {
        if self.alt == Alt::Held {
            self.alt = Alt::Used;
            cx.notify();
        }
    }

    /// Follows the keys pressed in the window. Returns whether it took the key, which opened the
    /// menu a mnemonic letter names with Alt.
    pub fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Alt used with a key is not a tap on Alt.
        self.use_alt(cx);
        let stroke = &event.keystroke;
        let modifiers = stroke.modifiers;
        if !modifiers.alt
            || modifiers.control
            || modifiers.shift
            || modifiers.platform
            || modifiers.function
        {
            return false;
        }
        let Some(index) = self.mnemonic(&stroke.key) else {
            return false;
        };
        // A binding of the keymap where the focus is, such as Alt+R in a find field, keeps its keys.
        let context = window.context_stack();
        let (bound, pending) = cx
            .key_bindings()
            .borrow()
            .bindings_for_input(std::slice::from_ref(stroke), &context);
        if !bound.is_empty() || pending {
            return false;
        }
        self.open_menu(index, window, cx);
        true
    }

    /// Opens the menu of title `index` from the keyboard, as Alt and its mnemonic do. In the
    /// compact layout the cascade opens at the title.
    pub fn open_menu(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_focus(window, cx);
        self.keyboard = true;
        cx.defer_in(window, move |this, window, cx| match this.layout {
            Layout::Compact => this.show_cascade(Some(index), window, cx),
            Layout::Full | Layout::Hidden => this.show(index, true, window, cx),
        });
        cx.notify();
    }

    /// The title whose mnemonic is `key`.
    fn mnemonic(&self, key: &str) -> Option<usize> {
        mnemonic_of(&self.titles, key)
    }

    /// Remembers what has the focus now, unless the bar or its menu already took it.
    fn keep_focus(&mut self, window: &Window, cx: &App) {
        if self.restore.is_none() && !self.keyboard && self.open.is_none() {
            self.restore = window.focused(cx).or_else(|| Some(self.home.clone()));
        }
    }

    /// Alt on its own: closes a menu that is open, takes the keys back from the bar, or gives it
    /// the keys.
    fn toggle_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            open.view.update(cx, |view, cx| view.close(window, cx));
        } else if self.keyboard {
            self.leave(window, cx);
        } else if self.layout == Layout::Compact {
            self.keep_focus(window, cx);
            self.keyboard = true;
            self.show_cascade(None, window, cx);
        } else {
            self.keep_focus(window, cx);
            self.keyboard = true;
            self.highlight = 0;
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Takes the keys off the bar, giving the focus back to where it was.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keyboard = false;
        if let Some(previous) = self.restore.take() {
            window.focus(&previous, cx);
        }
        cx.notify();
    }

    /// Opens the menu of title `index` below it, in place of the one that is open. With `keyboard`
    /// the first row is selected.
    fn show(&mut self, index: usize, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(build) = (self.source)(window, cx).get(index).cloned() else {
            return;
        };
        let weak = cx.weak_entity();
        let menu = build(Menu::new()).on_sideways(move |side, window, cx| {
            weak.update(cx, |this, cx| this.step(side, window, cx)).ok();
        });
        self.present(Some(index), menu, keyboard, window, cx);
    }

    /// Opens the titles as the rows of one menu below the button of the compact layout. With an
    /// `index`, moves into the submenu of that title.
    fn show_cascade(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let builds = (self.source)(window, cx);
        let menu = self
            .titles
            .iter()
            .zip(builds)
            .fold(Menu::new(), |menu, (title, build)| {
                menu.item(MenuItem::submenu(title.label.clone(), move |submenu| {
                    build(submenu)
                }))
            });
        let view = self.present(None, menu, true, window, cx);
        if let Some(index) = index {
            view.update(cx, |view, cx| view.enter(index, window, cx));
        }
    }

    /// Shows `menu` below its title and gives it the keys.
    fn present(
        &mut self,
        index: Option<usize>,
        menu: Menu,
        keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<MenuView> {
        self.keep_focus(window, cx);
        tip::hide(cx);
        let restore = self.restore.clone();
        let view = cx.new(|cx| MenuView::new(menu, restore, cx));
        let dismissed = cx.subscribe_in(&view, window, |this, _, _: &DismissEvent, _, cx| {
            this.open = None;
            this.keyboard = false;
            this.restore = None;
            cx.notify();
        });
        self.open = Some(Open {
            index,
            view: view.clone(),
            _dismissed: dismissed,
        });
        if let Some(index) = index {
            self.highlight = index;
        }
        let focus = view.read(cx).initial_focus();
        window.focus(&focus, cx);
        if keyboard {
            view.update(cx, |view, cx| view.select_first(window, cx));
        }
        cx.notify();
        view
    }

    /// Moves to the menu before or after the open one, which Left and Right in a menu ask for.
    fn step(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.open.as_ref().and_then(|open| open.index) else {
            return;
        };
        let to = self.next(index, side);
        cx.defer_in(window, move |this, window, cx| {
            this.show(to, true, window, cx);
        });
    }

    /// The title `side` of `from`, wrapping around.
    fn next(&self, from: usize, side: Side) -> usize {
        neighbour(from, side, self.titles.len())
    }

    /// The title under the pointer, if any.
    fn title_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.frames
            .iter()
            .position(|frame| frame.get().contains(&position))
    }

    /// Switches to the title the pointer moved onto while a menu is open.
    fn pointer_moved(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.open.as_ref().and_then(|open| open.index) else {
            return;
        };
        if let Some(index) = self.title_at(position).filter(|&index| index != open) {
            self.show(index, false, window, cx);
        }
    }

    /// Moves the lit title along while the bar has the keys.
    fn move_highlight(&mut self, side: Side, cx: &mut Context<Self>) {
        self.highlight = self.next(self.highlight, side);
        cx.notify();
    }

    /// Whether the mnemonic letters show: while Alt is down or the bar has the keys.
    fn shows_mnemonics(&self) -> bool {
        self.alt == Alt::Held || self.keyboard
    }

    fn render_title(
        &self,
        index: usize,
        title: &Title,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let lit = match &self.open {
            Some(open) => open.index == Some(index),
            None => self.keyboard && self.highlight == index,
        };
        let tones = Tones::of(cx);
        let frame = Rc::clone(&self.frames[index]);
        let label = match title.marked().filter(|_| self.shows_mnemonics()) {
            Some((at, mark)) => {
                let after = at + mark.len_utf8();
                div()
                    .flex()
                    .child(title.label[..at].to_owned())
                    .child(div().underline().child(mark.to_string()))
                    .child(title.label[after..].to_owned())
            }
            None => div().child(title.label.clone()),
        };
        tones
            .wear(button(("menu-bar-title", index), cx), lit)
            .px(zoomed(PADDING))
            .text_size(zoomed(TEXT_SIZE))
            .child(measure(frame))
            .child(label)
    }

    fn render_button(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lit = self.open.is_some() || self.keyboard;
        let tones = Tones::of(cx);
        tones
            .wear(button("menu-bar-button", cx), lit)
            .w(zoomed(HEIGHT + 4.0))
            .justify_center()
            .child(measure(Rc::clone(&self.button)))
            .child(Icon::new(IconName::Menu).with_size(zoomed(ICON_SIZE)))
    }

    /// The titles, or the one button, as the layout asks.
    fn render_entries(&self, cx: &mut Context<Self>) -> Div {
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .gap(px(1.0));
        match self.layout {
            Layout::Compact => row.child(self.render_button(cx)),
            Layout::Full | Layout::Hidden => row.children(
                self.titles
                    .iter()
                    .enumerate()
                    .map(|(index, title)| self.render_title(index, title, cx).into_any_element())
                    .collect::<Vec<_>>(),
            ),
        }
    }
}

/// The colors of a title: quiet at rest, with a pill under the pointer and a stronger one while
/// its menu is open.
#[derive(Clone, Copy)]
struct Tones {
    text: Hsla,
    lit_text: Hsla,
    hover: Hsla,
    open: Hsla,
}

impl Tones {
    fn of(cx: &App) -> Self {
        let foreground = cx.theme().foreground;
        Self {
            text: foreground.opacity(0.78),
            lit_text: foreground,
            hover: foreground.opacity(0.08),
            open: foreground.opacity(0.13),
        }
    }

    /// Dresses `title` for being `lit`, which a menu being open or the keys being on it does.
    fn wear(self, title: Stateful<Div>, lit: bool) -> Stateful<Div> {
        if lit {
            title.text_color(self.lit_text).bg(self.open)
        } else {
            title
                .text_color(self.text)
                .hover(move |style| style.bg(self.hover).text_color(self.lit_text))
        }
    }
}

/// The frame of a title or button, which presses open its menu.
fn button(id: impl Into<ElementId>, cx: &mut Context<MenuBar>) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .h(crisp(HEIGHT))
        .rounded(zoomed(RADIUS))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .whitespace_nowrap()
        // The title bar drags the window from any part of it that does not take the pointer.
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                this.pressed(event.position, window, cx);
            }),
        )
}

/// Records where its parent is drawn.
fn measure(frame: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    probe(move |bounds, _, _| frame.set(bounds))
}

impl MenuBar {
    /// Opens the menu of the title, or the cascade, that a press at `position` landed on.
    fn pressed(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_focus(window, cx);
        match self.layout {
            Layout::Compact => self.show_cascade(None, window, cx),
            Layout::Full | Layout::Hidden => {
                if let Some(index) = self.title_at(position) {
                    self.show(index, false, window, cx);
                }
            }
        }
    }
}

impl Render for MenuBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.layout == Layout::Hidden && !self.is_engaged() {
            return div().into_any_element();
        }
        let overlay = self.open.as_ref().map(|open| {
            let (view, index) = (open.view.clone(), open.index);
            let frame = index.map_or_else(|| self.button.get(), |index| self.frames[index].get());
            let moved = cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                this.pointer_moved(event.position, window, cx);
            });
            overlay_of(&view, Place::dropdown(frame), window, cx, |backdrop| {
                backdrop.on_mouse_move(moved)
            })
        });
        self.render_entries(cx)
            .id("menu-bar")
            .when(self.keyboard && self.open.is_none(), |bar| {
                bar.key_context(BAR_CONTEXT)
                    .track_focus(&self.focus)
                    .on_action(cx.listener(|this, _: &BarPrevious, _, cx| {
                        this.move_highlight(Side::Previous, cx);
                    }))
                    .on_action(cx.listener(|this, _: &BarNext, _, cx| {
                        this.move_highlight(Side::Next, cx);
                    }))
                    .on_action(cx.listener(|this, _: &BarOpen, window, cx| {
                        this.show(this.highlight, true, window, cx);
                    }))
                    .on_action(cx.listener(|this, _: &BarExit, window, cx| {
                        this.leave(window, cx);
                    }))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if let Some(index) = this.mnemonic(&event.keystroke.key) {
                            cx.stop_propagation();
                            this.show(index, true, window, cx);
                        }
                    }))
            })
            .children(overlay)
            .into_any_element()
    }
}

/// The title `side` of `from` among `count`, wrapping around.
fn neighbour(from: usize, side: Side, count: usize) -> usize {
    let count = count.max(1);
    match side {
        Side::Next => (from + 1) % count,
        Side::Previous => (from + count - 1) % count,
    }
}

/// The title whose mnemonic is the key `key`, when it is one letter.
fn mnemonic_of(titles: &[Title], key: &str) -> Option<usize> {
    let mut chars = key.chars();
    let (Some(key), None) = (chars.next(), chars.next()) else {
        return None;
    };
    let key = key.to_ascii_lowercase();
    titles.iter().position(|title| title.mnemonic == Some(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles() -> Vec<Title> {
        vec![
            Title::new("File").mnemonic('F'),
            Title::new("Selection").mnemonic('s'),
            Title::new("Help"),
        ]
    }

    #[test]
    fn the_neighbours_of_a_title_wrap_around() {
        assert_eq!(neighbour(0, Side::Next, 3), 1);
        assert_eq!(neighbour(2, Side::Next, 3), 0);
        assert_eq!(neighbour(0, Side::Previous, 3), 2);
        assert_eq!(neighbour(1, Side::Previous, 3), 0);
        assert_eq!(neighbour(0, Side::Next, 0), 0);
    }

    #[test]
    fn a_letter_finds_its_title_in_either_case() {
        let titles = titles();
        assert_eq!(mnemonic_of(&titles, "f"), Some(0));
        assert_eq!(mnemonic_of(&titles, "S"), Some(1));
        assert_eq!(mnemonic_of(&titles, "h"), None);
        assert_eq!(mnemonic_of(&titles, "fs"), None);
        assert_eq!(mnemonic_of(&titles, ""), None);
    }

    #[test]
    fn the_underlined_letter_is_the_first_one_that_matches() {
        assert_eq!(titles()[1].marked(), Some((0, 'S')));
        assert_eq!(
            Title::new("Terminal").mnemonic('r').marked(),
            Some((2, 'r'))
        );
        assert_eq!(Title::new("Edit").mnemonic('x').marked(), None);
        assert_eq!(titles()[2].marked(), None);
    }
}
