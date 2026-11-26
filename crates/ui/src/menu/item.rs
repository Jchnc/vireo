//! What a menu holds: items, separators, headers and sections of its own.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::{
    Action, AnyView, App, Context, FocusHandle, Hsla, SharedString, WeakEntity, Window,
};

use super::view::MenuView;

/// What an item does when it is chosen.
pub(super) type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Fills the menu an item opens beside itself, when it opens.
pub(super) type Submenu = Rc<dyn Fn(Menu) -> Menu>;

/// A row of a menu that can be chosen.
///
/// An item either dispatches an action ([`MenuItem::action`]), which also
/// shows the keys bound to it, runs a closure ([`MenuItem::on_click`]), or
/// opens another menu beside itself ([`MenuItem::submenu`]).
pub struct MenuItem {
    pub(super) label: SharedString,
    pub(super) icon: Option<IconName>,
    pub(super) action: Option<Box<dyn Action>>,
    pub(super) hint: Option<Box<dyn Action>>,
    pub(super) keys: Option<SharedString>,
    pub(super) handler: Option<Handler>,
    pub(super) submenu: Option<Submenu>,
    pub(super) disabled: bool,
    pub(super) danger: bool,
    pub(super) tick: Tick,
    pub(super) swatch: Option<Hsla>,
}

/// Where an item shows that it is on, if it does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tick {
    #[default]
    Off,
    /// Instead of the icon, which a row of a group of choices has no use for.
    InPlaceOfIcon,
    /// After the label, leaving the icon where it is.
    AtEnd,
}

impl MenuItem {
    /// An item labelled `label` that does nothing until given a handler.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            action: None,
            hint: None,
            keys: None,
            handler: None,
            submenu: None,
            disabled: false,
            danger: false,
            tick: Tick::Off,
            swatch: None,
        }
    }

    /// An item that opens a menu beside itself, which `build` fills when it
    /// opens, from an empty one. Submenus may hold submenus.
    ///
    /// ```ignore
    /// MenuItem::submenu("Copy", |menu| {
    ///     menu.item(MenuItem::new("Path").on_click(copy_path))
    ///         .item(MenuItem::new("Name").on_click(copy_name))
    /// })
    /// ```
    pub fn submenu(label: impl Into<SharedString>, build: impl Fn(Menu) -> Menu + 'static) -> Self {
        let mut item = Self::new(label);
        item.submenu = Some(Rc::new(build));
        item
    }

    /// An item that dispatches `action` to the view that had the focus,
    /// showing the keys currently bound to it.
    pub fn action(label: impl Into<SharedString>, action: impl Action) -> Self {
        Self::dispatch(label, Box::new(action))
    }

    /// [`MenuItem::action`] for an action that is already boxed, as a list of
    /// commands holds them.
    pub fn dispatch(label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        let mut item = Self::new(label);
        item.action = Some(action);
        item
    }

    /// Draws `icon` before the label.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Draws a dot of `color` before the label, where an icon would go.
    #[must_use]
    pub fn swatch(mut self, color: Hsla) -> Self {
        self.swatch = Some(color);
        self
    }

    /// Runs `run` when the item is chosen, after the menu has closed.
    #[must_use]
    pub fn on_click(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.handler = Some(Rc::new(run));
        self
    }

    /// Runs `run` on `view` when the item is chosen, if it still exists.
    #[must_use]
    pub fn on_view<T: 'static>(
        self,
        view: &WeakEntity<T>,
        run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let view = view.clone();
        self.on_click(move |window, cx| {
            let _ = view.update(cx, |this, cx| run(this, window, cx));
        })
    }

    /// Shows the live keys of `action` while the item does something else,
    /// as a closure that stands in for a command.
    #[must_use]
    pub fn hint(mut self, action: impl Action) -> Self {
        self.hint = Some(Box::new(action));
        self
    }

    /// Shows `keys`, such as `F2` or `Ctrl+Shift+C`, for a key that no
    /// action carries, or until the keymap names one.
    #[must_use]
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = Some(keys.into());
        self
    }

    /// Dims the item and makes it unavailable when `disabled`.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the item in the danger color, as for deleting.
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Marks the item as the current choice of a group.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.tick = if checked {
            Tick::InPlaceOfIcon
        } else {
            Tick::Off
        };
        self
    }

    /// Draws a tick at the end of the row while `marked`, for a list of things that are on or
    /// off. Unlike [`MenuItem::checked`], which takes the place of the icon, it leaves the icon
    /// where it is.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.tick = if marked { Tick::AtEnd } else { Tick::Off };
        self
    }
}

/// A color to choose among a row of them, drawn as a round swatch.
///
/// ```ignore
/// Menu::new().swatches(colors.map(|color| Swatch::new(color).checked(current == color)
///     .tooltip("Blue").on_click(pick)))
/// ```
pub struct Swatch {
    pub(super) color: Hsla,
    pub(super) mark: Hsla,
    pub(super) name: Option<SharedString>,
    pub(super) checked: bool,
    pub(super) handler: Option<Handler>,
}

impl Swatch {
    /// A swatch of `color`, with a white tick when it is the current one.
    pub fn new(color: Hsla) -> Self {
        Self {
            color,
            mark: Hsla::white(),
            name: None,
            checked: false,
            handler: None,
        }
    }

    /// The color of the tick, for a swatch that white would not show on.
    #[must_use]
    pub fn mark(mut self, mark: Hsla) -> Self {
        self.mark = mark;
        self
    }

    /// The name shown when the pointer rests on the swatch.
    #[must_use]
    pub fn tooltip(mut self, name: impl Into<SharedString>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Marks the swatch as the current choice.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Runs `run` when the swatch is chosen, after the menu has closed.
    #[must_use]
    pub fn on_click(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.handler = Some(Rc::new(run));
        self
    }

    /// Runs `run` on `view` when the swatch is chosen, if it still exists.
    #[must_use]
    pub fn on_view<T: 'static>(
        self,
        view: &WeakEntity<T>,
        run: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Self {
        let view = view.clone();
        self.on_click(move |window, cx| {
            let _ = view.update(cx, |this, cx| run(this, window, cx));
        })
    }
}

/// A view a menu hosts between its rows: a text field, a grid of choices,
/// anything that brings its own widgets and keys.
///
/// A section is a stop of the Tab key and keeps the focus handle given to it;
/// the menu moves the focus there itself, and the arrows leave it at its
/// edges. It is built before the menu opens, so it can read the state of the
/// window it belongs to.
///
/// ```ignore
/// Menu::new().section(Section::new(field_view, field_focus).autofocus())
/// ```
pub struct Section {
    pub(super) view: AnyView,
    pub(super) focus: FocusHandle,
    pub(super) autofocus: bool,
    pub(super) on_close: Option<Handler>,
}

impl Section {
    /// A section drawing `view`, whose keyboard focus is `focus`.
    pub fn new(view: impl Into<AnyView>, focus: FocusHandle) -> Self {
        Self {
            view: view.into(),
            focus,
            autofocus: false,
            on_close: None,
        }
    }

    /// Gives the section the focus when the menu opens, instead of the rows.
    #[must_use]
    pub fn autofocus(mut self) -> Self {
        self.autofocus = true;
        self
    }

    /// Runs `run` as the menu closes, however it closes and before what an
    /// item chosen does, such as to keep what was typed.
    #[must_use]
    pub fn on_close(mut self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(run));
        self
    }
}

/// Which way the Left and Right keys ask to leave a menu that belongs to a
/// row of menus, as a menu bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The menu before this one.
    Previous,
    /// The menu after this one.
    Next,
}

/// What a menu does when Left or Right has nowhere further to go in it.
pub(super) type Sideways = Rc<dyn Fn(Side, &mut Window, &mut App)>;

/// Closes a menu from outside of it, for what it hosts.
#[derive(Clone, Default)]
pub struct Closer(Rc<RefCell<Option<WeakEntity<MenuView>>>>);

impl Closer {
    /// Closes the menu, if it is open.
    pub fn close(&self, window: &mut Window, cx: &mut App) {
        let open = self.0.borrow().as_ref().and_then(WeakEntity::upgrade);
        if let Some(view) = open {
            view.update(cx, |view, cx| view.close(window, cx));
        }
    }

    /// Ties the closer to the menu it closes.
    pub(super) fn bind(&self, view: WeakEntity<MenuView>) {
        *self.0.borrow_mut() = Some(view);
    }
}

/// One line of a menu.
pub(super) enum Entry {
    Item(MenuItem),
    Separator,
    Header(SharedString),
    /// A row of colors, which the pointer chooses from.
    Swatches(Vec<Swatch>),
    /// A row of equal icon buttons, as one stop of the arrow keys.
    Quick(Vec<MenuItem>),
    /// A view of the caller's, with its own focus.
    Section(Section),
}

impl Entry {
    /// Whether the keyboard and pointer can land on the entry.
    pub(super) fn selectable(&self) -> bool {
        match self {
            Self::Item(item) => !item.disabled,
            Self::Quick(row) => row.iter().any(|button| !button.disabled),
            _ => false,
        }
    }
}

/// The content of a menu, built up in the order it is shown.
///
/// ```ignore
/// Menu::new()
///     .item(MenuItem::action("Close", CloseTab).icon(IconName::X))
///     .separator()
///     .item(MenuItem::new("Delete").danger().on_click(|_, _| {}))
/// ```
#[derive(Default)]
pub struct Menu {
    entries: Vec<Entry>,
    pub(super) width: Option<f32>,
    pub(super) closer: Closer,
    pub(super) sideways: Option<Sideways>,
}

impl Menu {
    /// An empty menu.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `item` at the end.
    #[must_use]
    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    /// Adds a hairline between groups; one that would open the menu, close
    /// it, or repeat another is left out.
    #[must_use]
    pub fn separator(mut self) -> Self {
        if !matches!(self.entries.last(), None | Some(Entry::Separator)) {
            self.entries.push(Entry::Separator);
        }
        self
    }

    /// Adds a small caption above the group that follows.
    #[must_use]
    pub fn header(mut self, text: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Header(text.into()));
        self
    }

    /// Adds a row of color swatches to choose from with the pointer.
    #[must_use]
    pub fn swatches(mut self, swatches: impl IntoIterator<Item = Swatch>) -> Self {
        self.entries
            .push(Entry::Swatches(swatches.into_iter().collect()));
        self
    }

    /// Adds a row of icon buttons, such as Cut, Copy and Paste, above a hairline.
    ///
    /// Each button is a [`MenuItem`] drawn as an icon alone, in a square the row divides
    /// evenly; its label, and its keys, show in a tip. An item without an icon has nothing to
    /// draw, so every one needs [`MenuItem::icon`]. The row belongs at the top of the menu, and
    /// the arrow keys walk it: Left and Right between its buttons, Up and Down out of it.
    ///
    /// ```ignore
    /// Menu::new().quick_actions([
    ///     MenuItem::action("Cut", Cut).icon(IconName::Scissors),
    ///     MenuItem::action("Copy", Copy).icon(IconName::Copy),
    /// ])
    /// ```
    #[must_use]
    pub fn quick_actions(mut self, buttons: impl IntoIterator<Item = MenuItem>) -> Self {
        let row: Vec<_> = buttons.into_iter().collect();
        if row.is_empty() {
            return self;
        }
        self.entries.push(Entry::Quick(row));
        self.separator()
    }

    /// Adds a section the caller draws.
    #[must_use]
    pub fn section(mut self, section: Section) -> Self {
        self.entries.push(Entry::Section(section));
        self
    }

    /// Gives the menu a fixed width in pixels, instead of fitting its rows.
    #[must_use]
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Runs `run` when Left is pressed in the menu itself, or Right on a row
    /// that opens nothing, so that the menus of a bar can follow one another.
    #[must_use]
    pub fn on_sideways(mut self, run: impl Fn(Side, &mut Window, &mut App) + 'static) -> Self {
        self.sideways = Some(Rc::new(run));
        self
    }

    /// A handle that closes this menu once it is open, for sections.
    pub fn closer(&self) -> Closer {
        self.closer.clone()
    }

    /// Applies `build` when `condition` holds.
    #[must_use]
    pub fn when(self, condition: bool, build: impl FnOnce(Self) -> Self) -> Self {
        if condition { build(self) } else { self }
    }

    /// Applies `build` to the value of `option`, when there is one.
    #[must_use]
    pub fn when_some<T>(self, option: Option<T>, build: impl FnOnce(Self, T) -> Self) -> Self {
        match option {
            Some(value) => build(self, value),
            None => self,
        }
    }

    /// Whether nothing is selectable or shown.
    pub fn is_empty(&self) -> bool {
        !self
            .entries
            .iter()
            .any(|entry| !matches!(entry, Entry::Separator))
    }

    /// The entries, without a separator left at the end.
    pub(super) fn into_entries(mut self) -> Vec<Entry> {
        while matches!(self.entries.last(), Some(Entry::Separator)) {
            self.entries.pop();
        }
        self.entries
    }
}

/// Where the Tab key can stop in a menu: its rows, as one, and each section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stop {
    Rows,
    /// The section at this entry.
    Section(usize),
}

/// What a line of a menu is to the Tab key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Section,
    /// Can be chosen.
    Row,
    Other,
}

impl Entry {
    pub(super) fn part(&self) -> Part {
        if matches!(self, Self::Section(_)) {
            Part::Section
        } else if self.selectable() {
            Part::Row
        } else {
            Part::Other
        }
    }
}

/// The stops of a menu in the order they are shown; the rows stand where the
/// first one that can be chosen is.
pub(super) fn stops(parts: impl IntoIterator<Item = Part>) -> Vec<Stop> {
    let mut stops = Vec::new();
    let mut rows = false;
    for (ix, part) in parts.into_iter().enumerate() {
        match part {
            Part::Section => stops.push(Stop::Section(ix)),
            Part::Row if !rows => {
                rows = true;
                stops.push(Stop::Rows);
            }
            Part::Row | Part::Other => {}
        }
    }
    stops
}

/// The stop after or before `current`, wrapping around; the first or last
/// when there is no current one.
pub(super) fn next_stop(stops: &[Stop], current: Option<Stop>, forward: bool) -> Option<Stop> {
    let len = stops.len();
    let at = current.and_then(|current| stops.iter().position(|stop| *stop == current));
    let next = match (at, forward) {
        (Some(at), true) => (at + 1) % len.max(1),
        (Some(at), false) => (at + len.max(1) - 1) % len.max(1),
        (None, true) => 0,
        (None, false) => len.checked_sub(1)?,
    };
    stops.get(next).copied()
}

/// Whether rows reserve room for an icon: when any of them has one, so
/// that labels line up whether or not their own row has an icon.
pub(super) fn has_icon_column(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| {
        matches!(entry, Entry::Item(item)
            if item.icon.is_some() || item.tick == Tick::InPlaceOfIcon || item.swatch.is_some())
    })
}

/// The keys to show: the live ones when the keymap has some, else the
/// ones written down with the item.
pub(super) fn resolve_shortcut(live: Option<String>, fallback: Option<&str>) -> Option<String> {
    live.or_else(|| fallback.map(str::to_owned))
}

/// The button of a quick row the selection lands on when it enters the row: `preferred` when it
/// can be chosen, so that Up and Down keep the column, else the nearest one that can.
pub(super) fn quick_land(row: &[MenuItem], preferred: usize) -> Option<usize> {
    (0..row.len())
        .filter(|&at| !row[at].disabled)
        .min_by_key(|&at| at.abs_diff(preferred))
}

/// The button a step from `from` reaches in a quick row, skipping the ones that cannot be
/// chosen; `None` at the end of the row, which does not wrap.
pub(super) fn quick_step(row: &[MenuItem], from: usize, forward: bool) -> Option<usize> {
    if forward {
        (from + 1..row.len()).find(|&at| !row[at].disabled)
    } else {
        (0..from).rev().find(|&at| !row[at].disabled)
    }
}

/// The entry the selection moves to from `current`, skipping what cannot
/// be chosen and wrapping around; `None` when nothing can be chosen.
pub(super) fn step(entries: &[Entry], current: Option<usize>, forward: bool) -> Option<usize> {
    let len = entries.len();
    if len == 0 {
        return None;
    }
    // With no selection yet, stepping starts just outside the first or
    // last entry, so that the first step lands on it.
    let start = match (current, forward) {
        (Some(at), _) => at,
        (None, true) => len - 1,
        (None, false) => 0,
    };
    (1..=len)
        .map(|offset| {
            if forward {
                (start + offset) % len
            } else {
                (start + len - offset) % len
            }
        })
        .find(|&at| entries[at].selectable())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> Vec<Entry> {
        Menu::new()
            .item(MenuItem::new("a"))
            .item(MenuItem::new("b").disabled(true))
            .separator()
            .header("More")
            .item(MenuItem::new("c"))
            .separator()
            .into_entries()
    }

    #[test]
    fn separators_stay_between_items() {
        let menu = Menu::new()
            .separator()
            .item(MenuItem::new("a"))
            .separator()
            .separator();
        assert_eq!(menu.entries.len(), 2);
        assert_eq!(menu.into_entries().len(), 1);
    }

    #[test]
    fn a_marked_item_keeps_its_icon_where_a_checked_one_gives_it_up() {
        let marked = MenuItem::new("a").icon(IconName::X).marked(true);
        assert!(marked.tick == Tick::AtEnd && marked.icon.is_some());
        let entries = Menu::new().item(marked).into_entries();
        assert!(has_icon_column(&entries));
    }

    #[test]
    fn a_menu_of_separators_is_empty() {
        assert!(Menu::new().separator().is_empty());
        assert!(!Menu::new().item(MenuItem::new("a")).is_empty());
    }

    #[test]
    fn the_icon_column_exists_when_any_row_has_an_icon() {
        let plain = Menu::new().item(MenuItem::new("a")).into_entries();
        assert!(!has_icon_column(&plain));
        let some = Menu::new()
            .item(MenuItem::new("a"))
            .item(MenuItem::new("b").icon(IconName::X))
            .into_entries();
        assert!(has_icon_column(&some));
        let checked = Menu::new()
            .item(MenuItem::new("a").checked(true))
            .into_entries();
        assert!(has_icon_column(&checked));
    }

    #[test]
    fn a_swatch_dot_takes_the_icon_column_and_a_swatch_row_is_not_selectable() {
        let dotted = Menu::new()
            .item(MenuItem::new("a").swatch(Hsla::white()))
            .into_entries();
        assert!(has_icon_column(&dotted));
        let row = Menu::new()
            .item(MenuItem::new("a"))
            .swatches([Swatch::new(Hsla::black()).checked(true)])
            .into_entries();
        assert!(!row[1].selectable());
        assert_eq!(step(&row, None, true), Some(0));
        assert_eq!(step(&row, Some(0), true), Some(0));
    }

    #[test]
    fn a_submenu_item_is_selectable_until_disabled_and_builds_lazily() {
        let built = Rc::new(std::cell::Cell::new(0));
        let counter = Rc::clone(&built);
        let item = MenuItem::submenu("More", move |menu| {
            counter.set(counter.get() + 1);
            menu.item(MenuItem::new("a"))
        });
        assert_eq!(built.get(), 0);
        let entries = Menu::new().item(item).into_entries();
        assert!(entries[0].selectable());
        let Entry::Item(item) = &entries[0] else {
            unreachable!("the entry is an item");
        };
        let opened = (item.submenu.as_ref().expect("a submenu"))(Menu::new());
        assert_eq!(built.get(), 1);
        assert!(!opened.is_empty());
        let disabled = Menu::new()
            .item(MenuItem::submenu("More", |menu| menu).disabled(true))
            .into_entries();
        assert!(!disabled[0].selectable());
    }

    fn sectioned() -> Vec<Part> {
        vec![
            Part::Section,
            Part::Other,
            Part::Row,
            Part::Row,
            Part::Section,
        ]
    }

    #[test]
    fn rows_are_one_stop_among_the_sections() {
        assert_eq!(
            stops(sectioned()),
            [Stop::Section(0), Stop::Rows, Stop::Section(4)]
        );
        assert_eq!(stops(menu().iter().map(Entry::part)), [Stop::Rows]);
        assert_eq!(stops([]), Vec::<Stop>::new());
    }

    #[test]
    fn the_tab_key_cycles_through_the_stops() {
        let stops = stops(sectioned());
        let next = |from, forward| next_stop(&stops, from, forward);
        assert_eq!(next(None, true), Some(Stop::Section(0)));
        assert_eq!(next(None, false), Some(Stop::Section(4)));
        assert_eq!(next(Some(Stop::Section(0)), true), Some(Stop::Rows));
        assert_eq!(next(Some(Stop::Section(4)), true), Some(Stop::Section(0)));
        assert_eq!(next(Some(Stop::Section(0)), false), Some(Stop::Section(4)));
        assert_eq!(next(Some(Stop::Rows), false), Some(Stop::Section(0)));
        assert_eq!(next_stop(&[], None, true), None);
    }

    #[test]
    fn live_keys_win_over_written_ones() {
        assert_eq!(
            resolve_shortcut(Some("Ctrl+W".into()), Some("Ctrl+Q")).as_deref(),
            Some("Ctrl+W")
        );
        assert_eq!(resolve_shortcut(None, Some("F2")).as_deref(), Some("F2"));
        assert_eq!(resolve_shortcut(None, None), None);
    }

    #[test]
    fn the_selection_skips_what_cannot_be_chosen() {
        let entries = menu();
        // Entries: a, b (disabled), separator, header, c.
        assert_eq!(step(&entries, None, true), Some(0));
        assert_eq!(step(&entries, Some(0), true), Some(4));
        assert_eq!(step(&entries, Some(4), true), Some(0));
        assert_eq!(step(&entries, None, false), Some(4));
        assert_eq!(step(&entries, Some(4), false), Some(0));
        assert_eq!(step(&entries, Some(0), false), Some(4));
    }

    fn clipboard() -> Vec<MenuItem> {
        vec![
            MenuItem::new("Cut"),
            MenuItem::new("Copy").disabled(true),
            MenuItem::new("Paste"),
        ]
    }

    #[test]
    fn a_quick_row_closes_with_a_hairline_and_is_one_stop() {
        let entries = Menu::new()
            .quick_actions(clipboard())
            .item(MenuItem::new("a"))
            .into_entries();
        assert!(matches!(entries[1], Entry::Separator));
        // The row is one entry whatever its buttons, selectable while one can be chosen.
        assert_eq!(step(&entries, None, true), Some(0));
        assert_eq!(step(&entries, Some(0), true), Some(2));
        assert_eq!(step(&entries, Some(2), true), Some(0));
        assert_eq!(stops(entries.iter().map(Entry::part)), [Stop::Rows]);
        let spent = Menu::new().quick_actions([MenuItem::new("Cut").disabled(true)]);
        assert!(!spent.into_entries()[0].selectable());
        assert!(Menu::new().quick_actions([]).is_empty());
    }

    #[test]
    fn the_selection_lands_on_the_nearest_button_that_can_be_chosen() {
        let row = clipboard();
        assert_eq!(quick_land(&row, 0), Some(0));
        assert_eq!(quick_land(&row, 2), Some(2));
        // Copy is off: the neighbour on the left is nearer than none, ties go to the left.
        assert_eq!(quick_land(&row, 1), Some(0));
        assert_eq!(quick_land(&row, 9), Some(2));
        let off = [MenuItem::new("Cut").disabled(true)];
        assert_eq!(quick_land(&off, 0), None);
        assert_eq!(quick_land(&[], 0), None);
    }

    #[test]
    fn the_arrows_walk_a_quick_row_past_disabled_buttons_without_wrapping() {
        let row = clipboard();
        assert_eq!(quick_step(&row, 0, true), Some(2));
        assert_eq!(quick_step(&row, 2, false), Some(0));
        assert_eq!(quick_step(&row, 2, true), None);
        assert_eq!(quick_step(&row, 0, false), None);
        assert_eq!(quick_step(&[], 0, true), None);
    }

    #[test]
    fn nothing_is_chosen_from_a_menu_of_disabled_items() {
        let entries = Menu::new()
            .item(MenuItem::new("a").disabled(true))
            .into_entries();
        assert_eq!(step(&entries, None, true), None);
        assert_eq!(step(&[], None, true), None);
    }
}
