//! The open menu: its look, and how the keyboard and pointer drive it.

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, BoxShadow, ClickEvent, Context, DismissEvent, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, hsla, point, px,
};

use super::item::{Entry, Menu, MenuItem, Swatch, has_icon_column, resolve_shortcut, step};
use super::{
    CONTEXT, Confirm, Dismiss, Lookup, SelectFirst, SelectLast, SelectNext, SelectPrevious,
    ShortcutLookup,
};
use crate::Shortcut;

const MIN_WIDTH: f32 = 220.0;
const MAX_WIDTH: f32 = 380.0;
const PADDING: f32 = 5.0;
const ROW_HEIGHT: f32 = 26.0;
const ROW_RADIUS: f32 = 6.0;
const ROW_PADDING: f32 = 8.0;
const ICON_SIZE: f32 = 14.0;
const TEXT_SIZE: f32 = 13.0;
const SWATCH_SIZE: f32 = 18.0;
const DOT_SIZE: f32 = 10.0;

/// The menu as it is shown.
pub(super) struct MenuView {
    entries: Vec<Entry>,
    /// The keys drawn for each entry, resolved when the menu opens.
    keys: Vec<Option<SharedString>>,
    icon_column: bool,
    selected: Option<usize>,
    pub(super) focus: FocusHandle,
    /// What had the focus before the menu took it.
    restore: Option<FocusHandle>,
}

impl EventEmitter<DismissEvent> for MenuView {}

impl Focusable for MenuView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl MenuView {
    pub(super) fn new(menu: Menu, restore: Option<FocusHandle>, cx: &mut Context<Self>) -> Self {
        let entries = menu.into_entries();
        let lookup = cx.try_global::<ShortcutLookup>().map(|lookup| lookup.0);
        let keys = entries
            .iter()
            .map(|entry| match entry {
                Entry::Item(item) => shortcut_of(item, lookup, cx),
                Entry::Separator | Entry::Header(_) | Entry::Swatches(_) => None,
            })
            .collect();
        Self {
            icon_column: has_icon_column(&entries),
            entries,
            keys,
            selected: None,
            focus: cx.focus_handle(),
            restore,
        }
    }

    /// Closes the menu, returning the focus to where it was.
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        if let Some(previous) = &self.restore {
            window.focus(previous, cx);
        }
        cx.emit(DismissEvent);
    }

    /// Closes the menu, then does what the item at `ix` does. The focus is
    /// back where it was by then, so an action reaches the view it is for,
    /// and an item that moves the focus keeps its choice.
    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Entry::Item(item)) = self.entries.get(ix).filter(|entry| entry.selectable())
        else {
            return;
        };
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

    fn select(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.selected = step(&self.entries, self.selected, forward);
        cx.notify();
    }

    fn select_edge(&mut self, first: bool, cx: &mut Context<Self>) {
        // One step from before the first, or after the last, entry.
        self.selected = step(&self.entries, None, first);
        cx.notify();
    }

    fn hover(&mut self, ix: usize, hovered: bool, window: &Window, cx: &mut Context<Self>) {
        if hovered && self.selected != Some(ix) {
            self.selected = Some(ix);
            cx.notify();
        } else if !hovered && self.selected == Some(ix) && !window.last_input_was_keyboard() {
            self.selected = None;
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
        let icon = item.icon.or(item.checked.then_some(IconName::Check));
        let keys = self.keys[ix].clone();
        div()
            .id(("menu-item", ix))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(ROW_PADDING))
            .h(px(ROW_HEIGHT))
            .px(px(ROW_PADDING))
            .rounded(px(ROW_RADIUS))
            .cursor_default()
            .text_color(tone)
            .when(item.disabled, |row| row.opacity(0.45))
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
            .when(self.icon_column, |row| {
                row.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(ICON_SIZE))
                        .text_color(icon_tone)
                        .children(icon.map(|icon| Icon::new(icon).with_size(px(ICON_SIZE))))
                        .children(item.swatch.filter(|_| icon.is_none()).map(dot)),
                )
            })
            .child(div().flex_1().whitespace_nowrap().child(item.label.clone()))
            .children(keys.map(|keys| div().ml(px(16.0)).child(Shortcut::new(&keys).subtle())))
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
            blur_radius: px(3.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(0.0, 0.0, 0.0, spread),
            offset: point(px(0.0), px(10.0)),
            blur_radius: px(28.0),
            spread_radius: px(-6.0),
            inset: false,
        },
    ]
}

/// The dot of an item that has a color rather than an icon.
fn dot(color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(DOT_SIZE))
        .rounded_full()
        .bg(color)
}

/// A row of color swatches, the current one ticked.
fn swatch_row(
    ix: usize,
    swatches: &[Swatch],
    theme: &Theme,
    cx: &mut Context<MenuView>,
) -> impl IntoElement + use<> {
    let ring = theme.popover_foreground.opacity(0.55);
    let border = theme.popover_foreground.opacity(0.12);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(ROW_HEIGHT + 4.0))
        .px(px(ROW_PADDING))
        .children(swatches.iter().enumerate().map(|(at, swatch)| {
            let (color, mark) = (swatch.color, swatch.mark);
            div()
                .id(("menu-swatch", ix * 64 + at))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(SWATCH_SIZE))
                .rounded_full()
                .bg(color)
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .hover(move |style| style.border_2().border_color(ring))
                .when(swatch.checked, |el| {
                    el.child(
                        Icon::new(IconName::Check)
                            .with_size(px(ICON_SIZE - 3.0))
                            .text_color(mark),
                    )
                })
                .when_some(swatch.name.clone(), |el, name| {
                    el.tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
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
        .px(px(ROW_PADDING))
        .pt(px(if first { 4.0 } else { 9.0 }))
        .pb(px(3.0))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(muted)
        .child(text.to_uppercase())
}

impl Render for MenuView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .map(|(ix, entry)| match entry {
                Entry::Item(item) => self.render_item(ix, item, &theme, cx).into_any_element(),
                Entry::Separator => div()
                    .flex_none()
                    .h(px(1.0))
                    .mx(px(4.0))
                    .my(px(4.0))
                    .bg(theme.border)
                    .into_any_element(),
                Entry::Header(text) => {
                    header(text, ix == 0, theme.muted_foreground).into_any_element()
                }
                Entry::Swatches(row) => swatch_row(ix, row, &theme, cx).into_any_element(),
            })
            .collect();
        div()
            .id("menu")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.select(true, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.select(false, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.select_edge(true, cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| this.select_edge(false, cx)))
            .on_action(cx.listener(|this, _: &Confirm, window, cx| {
                if let Some(ix) = this.selected {
                    this.activate(ix, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Dismiss, window, cx| this.close(window, cx)))
            .occlude()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .min_w(px(MIN_WIDTH))
            .max_w(px(MAX_WIDTH))
            .p(px(PADDING))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(px(TEXT_SIZE))
            .border_1()
            .border_color(theme.border)
            .rounded(px(8.0))
            .shadow(shadow(theme.is_dark()))
            .children(rows)
    }
}
