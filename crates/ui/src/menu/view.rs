//! The open menu: its look, and how the keyboard and pointer drive it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Bounds, BoxShadow, ClickEvent, Context, DismissEvent, Entity,
    EntityId, EventEmitter, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseMoveEvent, ParentElement as _, Pixels, Point, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, canvas,
    div, hsla, point, px,
};

use super::intent::{Area, Trail, Xy, heading_into};
use super::item::{
    Entry, Menu, MenuItem, Side, Sideways, Stop, Swatch, Tick, has_icon_column, next_stop,
    quick_land, quick_step, resolve_shortcut, step, stops,
};
use super::{
    CONTEXT, CloseSubmenu, Confirm, Dismiss, Lookup, NextStop, OpenSubmenu, PreviousStop,
    SelectFirst, SelectLast, SelectNext, SelectPrevious, ShortcutLookup,
};
use crate::Shortcut;
use crate::form::tone::DISABLED_OPACITY;
use crate::measure::{cover, probe};
use crate::overlay::overlay;
use crate::placement::{Place, placed};
use crate::scrollbar::{popup_gutter, popup_scrollbar};
use crate::tip::{self, Tip};
use crate::zoom::zoomed;

const MIN_WIDTH: f32 = 220.0;
const MAX_WIDTH: f32 = 380.0;
const PADDING: f32 = 5.0;
const BORDER: f32 = 1.0;
const ROW_HEIGHT: f32 = 26.0;
const ROW_RADIUS: f32 = 6.0;
const ROW_PADDING: f32 = 8.0;
const ICON_SIZE: f32 = 14.0;
const TEXT_SIZE: f32 = 13.0;
const SWATCH_SIZE: f32 = 18.0;
const DOT_SIZE: f32 = 10.0;
/// The height of a quick row's buttons, which divide its width evenly.
const QUICK_HEIGHT: f32 = 28.0;
const QUICK_ICON_SIZE: f32 = 15.0;
/// How much of the text color tints a quick button at rest, and pressed.
const QUICK_REST: f32 = 0.05;
const QUICK_PRESSED: f32 = 0.22;
/// How long the pointer rests on a row before its submenu opens, or before a row it crossed
/// over to takes the place of an open submenu it was heading for.
const INTENT_DELAY: Duration = Duration::from_millis(200);
/// How far a submenu overlaps the menu it opens from, so that the two read as one.
const SUBMENU_OVERLAP: f32 = 2.0;

/// The submenu a menu has open.
struct Child {
    /// The row it opened from.
    ix: usize,
    view: Entity<MenuView>,
    /// Where it was last drawn.
    frame: Rc<Cell<Bounds<Pixels>>>,
}

/// The menu as it is shown.
pub(super) struct MenuView {
    entries: Vec<Entry>,
    /// The keys drawn for each entry, resolved when the menu opens.
    keys: Vec<Option<SharedString>>,
    /// The keys drawn in the tip of each button of a quick row, by the entry of the row.
    quick_keys: Vec<Vec<Option<SharedString>>>,
    icon_column: bool,
    /// The width the menu was given, if it was.
    width: Option<f32>,
    /// Whether the menu has closed, which its sections hear of once.
    closed: bool,
    selected: Option<usize>,
    /// The button of a quick row that the selection is on, when it is on one.
    quick: usize,
    /// The row the pointer is on.
    hovered: Option<usize>,
    /// Where each row was last drawn, which a submenu opens beside.
    rows: Vec<Rc<Cell<Bounds<Pixels>>>>,
    /// Where the menu was last drawn.
    frame: Rc<Cell<Bounds<Pixels>>>,
    /// What the menu hangs from, which tells how tall it may be; set by whatever shows it.
    place: Cell<Option<Place>>,
    /// How far the rows are scrolled, when there are more than the menu has room for.
    scroll: ScrollHandle,
    /// Whether the rows overflowed the menu when it was last drawn, which gives them the gutter
    /// of the scrollbar.
    overflowing: Rc<Cell<bool>>,
    child: Option<Child>,
    /// The menu this one is a submenu of.
    parent: Option<WeakEntity<MenuView>>,
    /// What Left and Right do at the edge of the first menu of a chain.
    sideways: Option<Sideways>,
    trail: Trail,
    /// Waits out [`INTENT_DELAY`] for the row the pointer rests on.
    intent: Task<()>,
    pub(super) focus: FocusHandle,
    /// What had the focus before the menu took it; only the first menu of a chain has one.
    restore: Option<FocusHandle>,
}

impl EventEmitter<DismissEvent> for MenuView {}

impl Focusable for MenuView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MenuView {
    /// The first menu of a chain, which gives the focus back to `restore` when it closes.
    pub(super) fn new(menu: Menu, restore: Option<FocusHandle>, cx: &mut Context<Self>) -> Self {
        Self::build(menu, restore, None, cx)
    }

    fn build(
        menu: Menu,
        restore: Option<FocusHandle>,
        parent: Option<WeakEntity<Self>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (width, closer, sideways) = (menu.width, menu.closer.clone(), menu.sideways.clone());
        let entries = menu.into_entries();
        let lookup = cx.try_global::<ShortcutLookup>().map(|lookup| lookup.0);
        let keys = entries
            .iter()
            .map(|entry| match entry {
                Entry::Item(item) => shortcut_of(item, lookup, cx),
                Entry::Quick(_)
                | Entry::Separator
                | Entry::Header(_)
                | Entry::Swatches(_)
                | Entry::Section(_) => None,
            })
            .collect();
        let quick_keys = entries
            .iter()
            .map(|entry| match entry {
                Entry::Quick(row) => row
                    .iter()
                    .map(|button| shortcut_of(button, lookup, cx))
                    .collect(),
                _ => Vec::new(),
            })
            .collect();
        let view = Self {
            icon_column: has_icon_column(&entries),
            width,
            closed: false,
            rows: entries.iter().map(|_| Rc::default()).collect(),
            entries,
            keys,
            quick_keys,
            selected: None,
            quick: 0,
            hovered: None,
            frame: Rc::default(),
            place: Cell::new(None),
            scroll: ScrollHandle::new(),
            overflowing: Rc::default(),
            child: None,
            parent,
            sideways,
            trail: Trail::default(),
            intent: Task::ready(()),
            focus: cx.focus_handle(),
            restore,
        };
        closer.bind(cx.weak_entity());
        view
    }

    /// Tells the menu what it hangs from, so that it keeps to the room there is.
    pub(super) fn set_place(&self, place: Place) {
        self.place.set(Some(place));
    }

    /// Closes the menu and the submenus around it, returning the focus to where it was.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(parent) = self.parent.as_ref().and_then(WeakEntity::upgrade) {
            parent.update(cx, |parent, cx| parent.close(window, cx));
            return;
        }
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        self.selected = None;
        let hooks: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Section(section) => section.on_close.clone(),
                _ => None,
            })
            .collect();
        for hook in hooks {
            hook(window, cx);
        }
        if let Some(previous) = &self.restore {
            window.focus(previous, cx);
        }
        cx.emit(DismissEvent);
    }

    /// What takes the focus when the menu opens: the section that asks for it, or the menu.
    pub(super) fn initial_focus(&self) -> FocusHandle {
        self.entries
            .iter()
            .find_map(|entry| match entry {
                Entry::Section(section) if section.autofocus => Some(section.focus.clone()),
                _ => None,
            })
            .unwrap_or_else(|| self.focus.clone())
    }

    /// Closes this menu alone when it is a submenu; the first menu of a chain closes it all.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.parent.as_ref().and_then(WeakEntity::upgrade) {
            Some(parent) => parent.update(cx, |parent, cx| parent.close_child(window, cx)),
            None => self.close(window, cx),
        }
    }

    /// Closes the menu, then does what the item at `ix` does. The focus is
    /// back where it was by then, so an action reaches the view it is for,
    /// and an item that moves the focus keeps its choice. An item that opens
    /// a submenu opens it instead.
    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let item = match self.entries.get(ix) {
            Some(Entry::Item(item)) if !item.disabled => item,
            Some(Entry::Quick(row)) => match row.get(self.quick) {
                Some(button) if !button.disabled => button,
                _ => return,
            },
            _ => return,
        };
        if item.submenu.is_some() {
            self.open_submenu(ix, true, window, cx);
            return;
        }
        let handler = item.handler.clone();
        let action = item.action.as_ref().map(|action| action.boxed_clone());
        self.close(window, cx);
        if let Some(handler) = handler {
            handler(window, cx);
        } else if let Some(action) = action {
            window.dispatch_action(action, cx);
        }
    }

    /// Closes the menu, then does what swatch `swatch` of the row at `ix`
    /// does.
    fn choose(&mut self, ix: usize, swatch: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Entry::Swatches(row)) = self.entries.get(ix) else {
            return;
        };
        let handler = row.get(swatch).and_then(|swatch| swatch.handler.clone());
        self.close(window, cx);
        if let Some(handler) = handler {
            handler(window, cx);
        }
    }

    /// Moves the selection one row on. Past the last row, or from a section,
    /// it goes to the next stop instead when the menu has several.
    fn select(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let several = self.stops().len() > 1;
        if several && !self.focus.is_focused(window) {
            self.step_stop(forward, window, cx);
            return;
        }
        let selected = step(&self.entries, self.selected, forward);
        let wrapped = selected.zip(self.selected).is_some_and(|(next, from)| {
            if forward { next <= from } else { next >= from }
        });
        if several && wrapped {
            self.step_stop(forward, window, cx);
        } else {
            self.select_row(selected, window, cx);
        }
    }

    fn stops(&self) -> Vec<Stop> {
        stops(self.entries.iter().map(Entry::part))
    }

    /// The stop the focus is in: a section holding it, or the rows.
    fn current_stop(&self, stops: &[Stop], window: &Window, cx: &App) -> Option<Stop> {
        stops.iter().copied().find(|stop| match stop {
            Stop::Rows => self.focus.is_focused(window),
            Stop::Section(ix) => matches!(
                self.entries.get(*ix),
                Some(Entry::Section(section)) if section.focus.contains_focused(window, cx)
            ),
        })
    }

    /// Moves the focus to the next or previous stop, wrapping around.
    fn step_stop(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.stops();
        let current = self.current_stop(&stops, window, cx);
        let Some(stop) = next_stop(&stops, current, forward) else {
            return;
        };
        match stop {
            Stop::Rows => {
                window.focus(&self.focus, cx);
                self.select_edge(forward, window, cx);
            }
            Stop::Section(ix) => {
                if let Some(Entry::Section(section)) = self.entries.get(ix) {
                    let focus = section.focus.clone();
                    window.focus(&focus, cx);
                }
                self.select_row(None, window, cx);
            }
        }
    }

    /// Selects the first row that can be chosen, as when a menu opens from the keyboard.
    pub(super) fn select_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.select_edge(true, window, cx);
    }

    fn select_edge(&mut self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        // One step from before the first, or after the last, entry.
        let selected = step(&self.entries, None, first);
        self.select_row(selected, window, cx);
    }

    /// Selects row `ix`, closing the submenu of any other row.
    fn select_row(&mut self, ix: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Entry::Quick(row)) = ix.and_then(|ix| self.entries.get(ix)) {
            self.quick = quick_land(row, self.quick).unwrap_or_default();
        }
        self.selected = ix;
        if let Some(ix) = ix.filter(|_| window.last_input_was_keyboard()) {
            self.reveal(ix);
        }
        if self
            .child
            .as_ref()
            .is_some_and(|child| Some(child.ix) != ix)
        {
            self.close_child(window, cx);
        }
        cx.notify();
    }

    /// Scrolls row `ix` into view when the menu scrolls, as the keys move the selection.
    fn reveal(&self, ix: usize) {
        let (Some(row), view) = (self.scroll.bounds_for_item(ix), self.scroll.bounds()) else {
            return;
        };
        let shift = reveal_shift(
            row.top().as_f32(),
            row.bottom().as_f32(),
            view.top().as_f32(),
            view.bottom().as_f32(),
        );
        if shift != 0.0 {
            let mut offset = self.scroll.offset();
            offset.y += px(shift);
            self.scroll.set_offset(offset);
        }
    }

    /// Moves the selection to the next or previous button of the quick row it is on, when it is
    /// on one and there is a button to go to.
    fn step_quick(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(Entry::Quick(row)) = self.selected.and_then(|ix| self.entries.get(ix)) else {
            return false;
        };
        let Some(next) = quick_step(row, self.quick, forward) else {
            return false;
        };
        self.quick = next;
        cx.notify();
        true
    }

    fn hover(&mut self, ix: usize, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !hovered {
            if self.hovered == Some(ix) {
                self.hovered = None;
            }
            // A row stays lit while its submenu is open, as the pointer may be in it.
            let open = self.child.as_ref().is_some_and(|child| child.ix == ix);
            if self.selected == Some(ix) && !open && !window.last_input_was_keyboard() {
                self.selected = None;
                cx.notify();
            }
            return;
        }
        self.hovered = Some(ix);
        if self.heading_for_child(ix, window) {
            // On the way to the submenu, across other rows: leave it open, and move on only
            // once the pointer rests on this row.
            self.after_intent(ix, window, cx);
            return;
        }
        self.select_row(Some(ix), window, cx);
        if self.opens_submenu(ix) {
            self.after_intent(ix, window, cx);
        }
    }

    /// Whether the pointer, having entered row `ix`, is crossing toward the open submenu.
    fn heading_for_child(&self, ix: usize, window: &Window) -> bool {
        let Some(child) = self.child.as_ref().filter(|child| child.ix != ix) else {
            return false;
        };
        let (from, to) = self.trail.course(xy(window.mouse_position()));
        heading_into(from, to, area(child.frame.get()))
    }

    fn opens_submenu(&self, ix: usize) -> bool {
        matches!(
            self.entries.get(ix),
            Some(Entry::Item(item)) if item.submenu.is_some() && !item.disabled
        )
    }

    /// Takes up row `ix`, opening its submenu, when the pointer is still on it after
    /// [`INTENT_DELAY`].
    fn after_intent(&mut self, ix: usize, window: &Window, cx: &mut Context<Self>) {
        self.intent = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(INTENT_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.hovered == Some(ix) {
                    this.select_row(Some(ix), window, cx);
                    this.open_submenu(ix, false, window, cx);
                }
            });
        });
    }

    /// Opens the submenu of row `ix` beside it. With `focus`, the keyboard moves into it and
    /// lands on its first row.
    fn open_submenu(
        &mut self,
        ix: usize,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Entry::Item(item)) = self.entries.get(ix) else {
            return;
        };
        let Some(build) = item.submenu.clone().filter(|_| !item.disabled) else {
            return;
        };
        self.selected = Some(ix);
        if self.child.as_ref().is_none_or(|child| child.ix != ix) {
            let menu = build(Menu::new());
            if menu.is_empty() {
                return;
            }
            self.close_child(window, cx);
            let parent = cx.weak_entity();
            let view = cx.new(|cx| Self::build(menu, None, Some(parent), cx));
            let frame = view.read(cx).frame.clone();
            self.child = Some(Child { ix, view, frame });
        }
        if let Some(child) = self.child.as_ref().filter(|_| focus) {
            let handle = child.view.read(cx).focus.clone();
            window.focus(&handle, cx);
            child
                .view
                .update(cx, |view, cx| view.select_edge(true, window, cx));
        }
        cx.notify();
    }

    /// Selects row `ix` and moves into the submenu it opens, as a menu bar does for a title.
    pub(super) fn enter(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.select_row(Some(ix), window, cx);
        self.open_submenu(ix, true, window, cx);
    }

    /// What Left and Right do at the edge of the chain of menus this one belongs to.
    fn sideways(&self, cx: &App) -> Option<Sideways> {
        match self.parent.as_ref().and_then(WeakEntity::upgrade) {
            Some(parent) => parent.read(cx).sideways(cx),
            None => self.sideways.clone(),
        }
    }

    /// Asks the menu bar to move to the neighbouring menu, if there is one.
    fn go_sideways(&self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(hook) = self.sideways(cx) {
            hook(side, window, cx);
        }
    }

    /// Closes the open submenu, and the ones inside it, taking the focus back.
    fn close_child(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.child.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn render_item(
        &self,
        ix: usize,
        item: &MenuItem,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = self.selected == Some(ix) && !item.disabled;
        let (tone, icon_tone, highlight) = if item.danger {
            (theme.danger, theme.danger, theme.danger.opacity(0.14))
        } else if selected {
            (
                theme.popover_foreground,
                theme.popover_foreground,
                theme.list_hover,
            )
        } else {
            (
                theme.popover_foreground,
                theme.muted_foreground,
                theme.list_hover,
            )
        };
        let icon = item
            .icon
            .or((item.tick == Tick::InPlaceOfIcon).then_some(IconName::Check));
        let keys = self.keys[ix].clone();
        let opens = item.submenu.is_some();
        let measured = Rc::clone(&self.rows[ix]);
        div()
            .id(("menu-item", ix))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(zoomed(ROW_PADDING))
            .h(zoomed(ROW_HEIGHT))
            .px(zoomed(ROW_PADDING))
            .rounded(zoomed(ROW_RADIUS))
            .cursor_default()
            .text_color(tone)
            .when(item.disabled, |row| row.opacity(DISABLED_OPACITY))
            .when(!item.disabled, |row| {
                row.on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                    this.hover(ix, *hovered, window, cx);
                }))
                .on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.activate(ix, window, cx);
                    },
                ))
            })
            .when(selected, |row| row.bg(highlight))
            .when(opens, |row| {
                // Measures the row, to open the submenu beside it.
                row.child(probe(move |bounds, _, _| measured.set(bounds)))
            })
            .when(self.icon_column, |row| {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(zoomed(ICON_SIZE))
                        .text_color(icon_tone)
                        .children(icon.map(|icon| Icon::new(icon).with_size(zoomed(ICON_SIZE))))
                        .children(item.swatch.filter(|_| icon.is_none()).map(dot)),
                )
            })
            .child(div().flex_1().whitespace_nowrap().child(item.label.clone()))
            .children(keys.map(|keys| div().ml(zoomed(16.0)).child(Shortcut::new(&keys).subtle())))
            .when(item.tick == Tick::AtEnd, |row| {
                row.child(
                    div().flex_none().ml(zoomed(16.0)).child(
                        Icon::new(IconName::Check)
                            .with_size(zoomed(ICON_SIZE))
                            .text_color(theme.popover_foreground),
                    ),
                )
            })
            .when(opens, |row| {
                // The arrow has a margin of its own inside its icon; pulling it out by that much
                // puts its tip where the shortcuts of the other rows end.
                row.child(
                    div().flex_none().mr(zoomed(-3.0)).child(
                        Icon::new(IconName::ChevronRight)
                            .with_size(zoomed(ICON_SIZE))
                            .text_color(theme.muted_foreground),
                    ),
                )
            })
    }
}

impl MenuView {
    /// One line of the menu as an element.
    fn render_entry(
        &self,
        ix: usize,
        entry: &Entry,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match entry {
            Entry::Item(item) => self.render_item(ix, item, theme, cx).into_any_element(),
            Entry::Separator => div()
                .flex_none()
                .h(zoomed(1.0))
                .mx(zoomed(4.0))
                .my(zoomed(4.0))
                .bg(theme.border)
                .into_any_element(),
            Entry::Header(text) => header(text, ix == 0, theme.muted_foreground).into_any_element(),
            Entry::Swatches(row) => swatch_row(ix, row, theme, window, cx).into_any_element(),
            Entry::Quick(row) => self
                .quick_row(ix, row, theme, window, cx)
                .into_any_element(),
            Entry::Section(section) => div()
                .flex_none()
                .child(section.view.clone())
                .into_any_element(),
        }
    }

    /// The rows, which scroll in a frame of their own that carries the scrollbar: the bar sits
    /// in a gutter of its own, so it never lies over a row.
    fn rows_frame(&self, rows: Vec<AnyElement>) -> impl IntoElement + use<> {
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_shrink(1.0)
            .min_h_0()
            .child(popup_scrollbar("menu-bar", &self.scroll))
            .child(
                div()
                    .id("menu-rows")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(px(1.0))
                    .pr(popup_gutter(&self.scroll))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
    }

    /// A row of icon buttons dividing the width of the menu evenly; the label and keys of each
    /// are in its tip.
    fn quick_row(
        &self,
        ix: usize,
        row: &[MenuItem],
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // Three clear steps: resting, selected by the pointer or the keys,
        // and pressed. The selected one is a firmer tint than a list row's
        // hover, which is as light as the resting tile.
        let rest = theme.popover_foreground.opacity(QUICK_REST);
        let pressed = theme.popover_foreground.opacity(QUICK_PRESSED);
        let buttons: Vec<_> = row
            .iter()
            .enumerate()
            .map(|(at, button)| {
                let selected = self.selected == Some(ix) && self.quick == at && !button.disabled;
                let (tone, highlight) = if button.danger {
                    (theme.danger, theme.danger.opacity(0.16))
                } else {
                    (theme.popover_foreground, theme.list_active)
                };
                let id = gpui_kit::ElementId::from(("menu-quick", ix * 64 + at));
                let mut tip = Tip::new(button.label.clone());
                if let Some(keys) = self.quick_keys[ix][at].clone() {
                    tip = tip.keys(keys);
                }
                let face = div()
                    .id(id.clone())
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .h(zoomed(QUICK_HEIGHT))
                    .rounded(zoomed(ROW_RADIUS))
                    .cursor_default()
                    .text_color(tone)
                    .bg(if selected { highlight } else { rest })
                    .when(button.disabled, |face| face.opacity(DISABLED_OPACITY))
                    .when(!button.disabled, |face| {
                        face.on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                            if *hovered {
                                this.quick = at;
                            }
                            this.hover(ix, *hovered, window, cx);
                        }))
                        .active(move |style| style.bg(pressed))
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.quick = at;
                                this.activate(ix, window, cx);
                            },
                        ))
                    })
                    .children(
                        button
                            .icon
                            .map(|icon| Icon::new(icon).with_size(zoomed(QUICK_ICON_SIZE))),
                    );
                tip::attach(face, &id, tip, window, cx)
            })
            .collect();
        div().flex().flex_none().gap(zoomed(3.0)).children(buttons)
    }
}

/// A point of the window as the pointer logic knows it.
fn xy(at: Point<Pixels>) -> Xy {
    Xy::new(at.x.as_f32(), at.y.as_f32())
}

/// The ground `bounds` cover, as the pointer logic knows it.
fn area(bounds: Bounds<Pixels>) -> Area {
    Area {
        left: bounds.left().as_f32(),
        top: bounds.top().as_f32(),
        right: bounds.right().as_f32(),
        bottom: bounds.bottom().as_f32(),
    }
}

/// The keys drawn beside `item`.
fn shortcut_of(item: &MenuItem, lookup: Option<Lookup>, cx: &App) -> Option<SharedString> {
    let action = item.hint.as_ref().or(item.action.as_ref());
    let live = lookup
        .zip(action)
        .and_then(|(lookup, action)| lookup(action.as_ref(), cx));
    resolve_shortcut(live, item.keys.as_deref()).map(SharedString::from)
}

/// Soft drop shadow, stronger on dark themes where it has less to show on.
fn shadow(dark: bool) -> Vec<BoxShadow> {
    let (edge, spread) = if dark { (0.30, 0.50) } else { (0.10, 0.16) };
    vec![
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, edge),
            offset: point(px(0.0), px(1.0)),
            blur_radius: zoomed(3.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, spread),
            offset: point(px(0.0), zoomed(10.0)),
            blur_radius: zoomed(28.0),
            spread_radius: zoomed(-6.0),
            inset: false,
        },
    ]
}

/// The dot of an item that has a color rather than an icon.
fn dot(color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .size(zoomed(DOT_SIZE))
        .rounded_full()
        .bg(color)
}

/// A row of color swatches, the current one ticked.
fn swatch_row(
    ix: usize,
    swatches: &[Swatch],
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<MenuView>,
) -> impl IntoElement + use<> {
    let ring = theme.popover_foreground.opacity(0.55);
    let border = theme.popover_foreground.opacity(0.12);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(zoomed(6.0))
        .h(zoomed(ROW_HEIGHT + 4.0))
        .px(zoomed(ROW_PADDING))
        .children(swatches.iter().enumerate().map(|(at, swatch)| {
            let (color, mark) = (swatch.color, swatch.mark);
            let id = gpui_kit::ElementId::from(("menu-swatch", ix * 64 + at));
            div()
                .id(id.clone())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(zoomed(SWATCH_SIZE))
                .rounded_full()
                .bg(color)
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .hover(move |style| style.border_2().border_color(ring))
                .when(swatch.checked, |el| {
                    el.child(
                        Icon::new(IconName::Check)
                            .with_size(zoomed(ICON_SIZE - 3.0))
                            .text_color(mark),
                    )
                })
                .when_some(swatch.name.clone(), |el, name| {
                    tip::attach(el, &id, name, window, cx)
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.choose(ix, at, window, cx);
                }))
        }))
}

/// A header's text: small, muted capitals.
fn header(text: &SharedString, first: bool, muted: Hsla) -> impl IntoElement + use<> {
    div()
        .flex_none()
        .px(zoomed(ROW_PADDING))
        .pt(zoomed(if first { 4.0 } else { 9.0 }))
        .pb(zoomed(3.0))
        .text_size(zoomed(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(muted)
        .child(text.to_uppercase())
}

/// The submenu of the row drawn at `row`: beside it, on the side with room, its first row level
/// with the row, and kept inside the window.
fn submenu(child: &Child, row: Bounds<Pixels>, cx: &App) -> impl IntoElement + use<> {
    // The row sits inside the padding and border of its menu; the submenu starts at the edge of
    // that menu instead, a little over it.
    let inset = zoomed(PADDING) + px(BORDER);
    let place = Place::beside(
        row,
        (inset - zoomed(SUBMENU_OVERLAP)).as_f32(),
        inset.as_f32(),
    );
    child.view.read(cx).set_place(place);
    overlay(placed(place), child.view.clone()).with_priority(gpui_kit::base::POPUP_PRIORITY)
}

/// An element that measures the menu, which the pointer logic of its parent needs.
fn measure(frame: Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement {
    probe(move |bounds, _, _| frame.set(bounds))
}

/// An element that draws the menu once more when the rows came to overflow it, or stopped doing
/// so: how much there is to scroll is only known once the rows are laid out, and the gutter of
/// the scrollbar depends on it.
fn watch_overflow(
    scroll: ScrollHandle,
    seen: Rc<Cell<bool>>,
    menu: EntityId,
) -> impl IntoElement + use<> {
    cover(canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            let overflowing = scroll.max_offset().y > px(0.5);
            if seen.replace(overflowing) != overflowing {
                cx.notify(menu);
                window.refresh();
            }
        },
    ))
}

/// How far to scroll rows so that the one at `row_top..row_bottom` shows in the view at
/// `view_top..view_bottom`: nothing when it does, and the least that brings it in when not. A
/// row taller than the view keeps its top.
fn reveal_shift(row_top: f32, row_bottom: f32, view_top: f32, view_bottom: f32) -> f32 {
    if row_top < view_top {
        view_top - row_top
    } else if row_bottom > view_bottom {
        (view_bottom - row_bottom).max(view_top - row_top)
    } else {
        0.0
    }
}

impl Render for MenuView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let measured = Rc::clone(&self.frame);
        let rows: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(ix, entry)| self.render_entry(ix, entry, &theme, window, cx))
            .collect();
        let open = self
            .child
            .as_ref()
            .map(|child| submenu(child, self.rows[child.ix].get(), cx));
        // A menu taller than the room where it opens, as every menu is at a large zoom or in a
        // short window, scrolls its rows.
        let height = window.viewport_size().height;
        let tallest = self
            .place
            .get()
            .map_or(height, |place| place.tallest(height));
        div()
            .id("menu")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(
                cx.listener(|this, _: &SelectNext, window, cx| this.select(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectPrevious, window, cx| this.select(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectFirst, window, cx| this.select_edge(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectLast, window, cx| this.select_edge(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &NextStop, window, cx| {
                this.step_stop(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PreviousStop, window, cx| {
                this.step_stop(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if let Some(ix) = this.selected {
                    this.activate(ix, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSubmenu, window, cx| {
                if this.step_quick(true, cx) {
                    return;
                }
                match this.selected.filter(|&ix| this.opens_submenu(ix)) {
                    Some(ix) => this.open_submenu(ix, true, window, cx),
                    None => this.go_sideways(Side::Next, window, cx),
                }
            }))
            .on_action(cx.listener(|this, _: &CloseSubmenu, window, cx| {
                if this.step_quick(false, cx) {
                    return;
                }
                if this.parent.is_some() {
                    this.leave(window, cx);
                } else {
                    this.go_sideways(Side::Previous, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.leave(window, cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                this.trail.push(xy(event.position));
            }))
            .occlude()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .min_w(zoomed(MIN_WIDTH))
            .max_w(zoomed(MAX_WIDTH))
            .max_h(tallest)
            .when_some(self.width, |menu, width| {
                menu.w(zoomed(width))
                    .min_w(zoomed(width))
                    .max_w(zoomed(width))
            })
            .p(zoomed(PADDING))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(zoomed(TEXT_SIZE))
            .border_1()
            .border_color(theme.border)
            .rounded(zoomed(8.0))
            .shadow(shadow(theme.is_dark()))
            .child(measure(measured))
            .child(watch_overflow(
                self.scroll.clone(),
                Rc::clone(&self.overflowing),
                cx.entity_id(),
            ))
            .child(self.rows_frame(rows))
            .children(open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_in_view_does_not_scroll_the_menu() {
        assert_eq!(reveal_shift(120.0, 146.0, 100.0, 400.0), 0.0);
        assert_eq!(reveal_shift(100.0, 126.0, 100.0, 400.0), 0.0);
        assert_eq!(reveal_shift(374.0, 400.0, 100.0, 400.0), 0.0);
    }

    #[test]
    fn a_row_above_the_view_scrolls_down_to_it() {
        assert_eq!(reveal_shift(80.0, 106.0, 100.0, 400.0), 20.0);
    }

    #[test]
    fn a_row_below_the_view_scrolls_up_to_it() {
        assert_eq!(reveal_shift(390.0, 416.0, 100.0, 400.0), -16.0);
    }

    #[test]
    fn a_row_taller_than_the_view_keeps_its_top_in_view() {
        assert_eq!(reveal_shift(350.0, 750.0, 100.0, 400.0), -250.0);
        assert_eq!(reveal_shift(350.0, 450.0, 100.0, 140.0), -250.0);
    }
}
