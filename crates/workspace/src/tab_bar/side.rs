//! The tabs of an editor group as a list down its left side, for
//! `workbench.tab_position` set to `side`.
//!
//! The list is the strip turned a quarter: it draws the same tabs and tab
//! group labels in the same order, takes the same drags, and keeps the same
//! [`TabStrip`](super::TabStrip) for its scroll and the gap a drop would
//! land in, which here runs from top to bottom. Its rows are
//! [`TabItem`](vireo_ui::list::TabItem)s of the row shape, so the file icon,
//! the name, the dot of unsaved changes and the close button on hover are
//! the ones the strip's tabs have.
//!
//! A tab group is a tinted card: its heading row on top, its tabs inside.
//! The list scrolls and aims drops by its direct children, so the card
//! cannot wrap them; each draws its own slice of it instead, the heading
//! the top and the group's last tab the bottom.

use vireo_ui::ScrollGutter as _;
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Stateful, StatefulInteractiveElement as _, Styled as _, canvas, div, px,
};
use vireo_ui::{Edge, Press, ResizeHandle};

use super::style::Capsule;
use super::{
    Children, Look, Metrics, Plan, Sources, TabStrip, accept_tab_drops, edge_fade, palette,
    strip_children, strip_end, style, toolbar,
};
use crate::group::{Axis, GroupId};
use crate::settings;
use crate::workspace::Workspace;
use vireo_ui::zoom::zoomed;

/// Room around the rows, and between them.
const PAD: f32 = 6.0;
const GAP: f32 = 2.0;

/// The card of a tab group: the room inside it, its corner radius, the
/// room above it and below it, and how tall its heading is.
const CARD_PAD: f32 = 3.0;
const CARD_RADIUS: f32 = 8.0;
const CARD_ABOVE: f32 = 3.0;
const CARD_BELOW: f32 = 6.0;
const HEADING: f32 = 24.0;

/// How much more of its color the heading of a card takes under the pointer.
const HEADING_HOVER: f32 = 0.08;

/// How tall the fade is where rows run out of view at the top or bottom.
const FADE: f32 = 20.0;

/// How tall the bar that shows where a drop lands is, and its glow.
const DROP_BAR: f32 = 2.0;

/// The card of the tab group a row is in, and whether the row is its last,
/// which closes the card.
#[derive(Clone, Copy)]
pub(super) struct Card {
    pub capsule: Capsule,
    pub last: bool,
}

/// One entry of the list: its row with the gap below, inside its slice of
/// the card of its tab group when it is in one.
pub(super) fn row(element: AnyElement, card: Option<Card>) -> AnyElement {
    let Some(Card { capsule, last }) = card else {
        return div()
            .w_full()
            .flex_none()
            .pb(zoomed(GAP))
            .child(element)
            .into_any_element();
    };
    let slice = div()
        .w_full()
        .px(zoomed(CARD_PAD))
        .bg(capsule.fill)
        .border_l_1()
        .border_r_1()
        .border_color(capsule.edge)
        .map(|el| {
            if last {
                el.pb(zoomed(CARD_PAD))
                    .border_b_1()
                    .rounded_b(zoomed(CARD_RADIUS))
            } else {
                el.pb(zoomed(GAP))
            }
        })
        .child(element);
    div()
        .w_full()
        .flex_none()
        .when(last, |el| el.pb(zoomed(CARD_BELOW)))
        .child(slice)
        .into_any_element()
}

/// The heading of the card of a tab group of `color`: the top of the card,
/// or the whole of it while the group is `collapsed`.
pub(super) fn heading(
    base: Stateful<Div>,
    capsule: Capsule,
    color: Hsla,
    collapsed: bool,
) -> Stateful<Div> {
    let hover = capsule.fill.blend(color.opacity(HEADING_HOVER));
    base.w_full()
        .h(zoomed(HEADING))
        .mt(zoomed(CARD_ABOVE))
        .pl(zoomed(10.0))
        .pr(zoomed(6.0))
        .gap(zoomed(6.0))
        .bg(capsule.fill)
        .border_1()
        .border_color(capsule.edge)
        .map(|el| {
            if collapsed {
                el.rounded(zoomed(CARD_RADIUS)).mb(zoomed(CARD_BELOW))
            } else {
                el.border_b_0().rounded_t(zoomed(CARD_RADIUS))
            }
        })
        .hover(move |style| style.bg(hover))
}

/// The list of the tabs of `group`, `width` pixels wide, with the buttons
/// for its active file above it and the edge that resizes it.
pub(crate) fn render(
    workspace: &Workspace,
    group: GroupId,
    width: f32,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(data) = workspace.group(group) else {
        return div().into_any_element();
    };
    let style = settings::tab_style(cx);
    let look = Look {
        style,
        metrics: style.metrics(),
        dark: theme.is_dark(),
        track: theme.tab_bar,
        focused: workspace.focused_group() == group,
        axis: Axis::Vertical,
    };
    let sources = Sources::of(workspace, data, cx);
    let plan = Plan::natural(data.tabs.len());
    let Children { elements, kinds } =
        strip_children(workspace, group, (&sources, &plan), look, cx);
    let strip = workspace.tab_strip(group);
    if let Some(strip) = strip {
        strip.set_layout(
            Axis::Vertical,
            kinds,
            (data.tabs.len(), data.pinned_len()),
            None,
        );
        strip.clamp();
        if strip.reveal(data.active) | strip.autoscroll() {
            cx.notify();
        }
    }
    let bar = strip.and_then(TabStrip::bar).map(|bar| {
        let color = bar
            .join
            .and_then(|id| data.tab_groups.get(id))
            .map_or(theme.primary, |tab_group| {
                palette::color(tab_group.color, look.dark)
            });
        drop_bar(bar.at, color)
    });
    let measure = workspace.tab_list_measurer(group);
    let resizing = workspace.resizing_tab_list() == Some(group);
    // The row has its own line below, so the buttons add none.
    let header = toolbar(
        workspace,
        group,
        (
            &Metrics {
                ruled: true,
                ..look.metrics
            },
            None,
        ),
        &theme,
        cx,
    );
    let list = accept_tab_drops(
        v_flex()
            .id(("tab-list", group.get()))
            .size_full()
            .p(zoomed(PAD))
            .overflow_y_scroll()
            .when_some(strip, |el, strip| el.track_scroll(strip.scroll()))
            .children(elements)
            .child(strip_end(
                group,
                Axis::Vertical,
                None,
                &look.metrics,
                &theme,
                cx,
            )),
        group,
        cx,
    );
    v_flex()
        .id(("tab-list-column", group.get()))
        .relative()
        .flex_none()
        .w(zoomed(width))
        .h_full()
        .bg(theme.tab_bar)
        .border_r_1()
        .border_color(theme.border)
        .child(header_row(data.tabs.len(), header, &theme))
        .child(list_area(list, bar, strip, theme.tab_bar))
        .child(
            canvas(move |bounds, _, _| measure(bounds), |_, (), _, _| {})
                .absolute()
                .size_full(),
        )
        .child(
            ResizeHandle::new(("tab-list-resize", group.get()), Edge::Right)
                .active(resizing)
                .on_press(cx.listener(move |this, press: &Press, _, cx| {
                    this.press_tab_list_edge(group, *press, cx);
                })),
        )
        .into_any_element()
}

/// The room the list scrolls in, with what is drawn over it: the bar that
/// shows where a drop lands, a fade over each edge that has rows out of view
/// behind it, and the scrollbar.
fn list_area(
    list: impl IntoElement,
    bar: Option<impl IntoElement>,
    strip: Option<&TabStrip>,
    track: Hsla,
) -> impl IntoElement {
    let (above, below) = strip.map_or((false, false), |strip| {
        let scroll = strip.scroll();
        style::fades(scroll.offset().y.as_f32(), scroll.max_offset().y.as_f32())
    });
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .child(list)
        .children(bar)
        .when(above, |el| {
            el.child(edge_fade(Axis::Vertical, true, FADE, 0.0, track))
        })
        .when(below, |el| {
            el.child(edge_fade(Axis::Vertical, false, FADE, 0.0, track))
        })
        .when_some(strip, |el, strip| {
            el.scroll_gutter().vertical_scrollbar(strip.scroll())
        })
}

/// The row above the list, as tall as the tab bar of a strip so it lines up
/// with the headers beside it: how many tabs the group has, and the buttons
/// for its active file.
fn header_row(tabs: usize, buttons: impl IntoElement, theme: &Theme) -> impl IntoElement {
    let count = if tabs == 1 {
        "1 tab".to_owned()
    } else {
        format!("{tabs} tabs")
    };
    super::list_header()
        .justify_between()
        .pl(zoomed(PAD + 6.0))
        .pr(zoomed(PAD))
        .border_color(theme.border)
        .child(
            div()
                .text_size(zoomed(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.muted_foreground)
                .child(count),
        )
        .child(buttons)
}

/// The bar that shows where a dragged tab or tab group would land, `y`
/// pixels from the top of the list: a line with rounded ends in the color
/// of the tab group the drop would join.
fn drop_bar(y: f32, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .left(zoomed(PAD))
        .right(zoomed(PAD))
        .top(px(y) - zoomed(DROP_BAR / 2.0))
        .h(zoomed(DROP_BAR))
        .rounded_full()
        .bg(color)
}
