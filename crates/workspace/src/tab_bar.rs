//! The tab strip of an editor group: its tabs, the labels of its tab groups,
//! and the buttons for the active tab.

mod group_panel;
mod icons;
mod insertion;
mod label;
mod menu;
mod palette;
mod plan;
mod seat;
mod side;
mod sizing;
mod strip;
mod style;
mod wrap;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::EditorView;
use vireo_ui::FileIcon;
use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::AppContext as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, ClickEvent, Context, Div, DragMoveEvent, Entity, ExternalPaths, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Window, div, linear_color_stop, linear_gradient, px,
};

pub(crate) use self::insertion::Dragged;
use self::insertion::Kind;
use self::label::Label;
use self::menu::TabMenu;
use self::plan::Plan;
use self::seat::{Seat, frame_element};
pub(crate) use self::side::render as render_list;
pub(crate) use self::strip::{DropBar, TabStrip};
use self::style::{BORDER, Capsule, Mark};
pub(crate) use self::style::{Metrics, stack_depth};
use crate::actions::OpenChanges;
use crate::browser::BrowserView;
use crate::drag::{DraggedFile, DraggedTab, DraggedTabGroup, TabChip};
use crate::file_icons;
use crate::group::{Axis, Entry, Group, GroupId, TabGroupId};
use crate::group_actions::SplitRight;
use crate::keybindings::with_shortcut;
use crate::settings::{self, PinnedTabSize, TabStyle};
use crate::workspace::{TabKey, Workspace, file_name, is_dirty, open_on_double_click};
use vireo_ui::list::{Pin, TabItem, TabShape, compact_width};
use vireo_ui::menu::ContextMenuExt as _;
use vireo_ui::top_bar;
use vireo_ui::zoom::{crisp, hairline, zoomed};

/// Registers the keys of the tab group panel.
pub(crate) fn init(cx: &mut App) {
    group_panel::init(cx);
}

/// The height of a tab bar in the style in effect, which the headers beside
/// it line up with: the one height of every bar along the top.
pub(crate) fn height(cx: &App) -> f32 {
    settings::tab_style(cx).metrics().bar
}

/// The frame of a tab strip: a row of the one height every bar along the top shares. The strip
/// or its tabs draw the line along its foot.
pub(crate) fn frame() -> Div {
    top_bar::row()
}

/// The frame of a tab strip that wraps: as tall as its rows make it, and no lower than the bar.
fn growing_frame() -> Div {
    top_bar::growing_row()
}

/// The header over a list of tabs, which stands level with the strips beside it.
pub(crate) fn list_header() -> Div {
    top_bar::bar()
}

/// The width of the drop bar's line.
const BAR_WIDTH: f32 = 2.0;

/// How much of a tab stays when it is picked up: the strip shows where it
/// came from.
const PICKED_UP_OPACITY: f32 = 0.4;

/// What a strip is drawn with.
#[derive(Clone, Copy)]
struct Look {
    style: TabStyle,
    metrics: Metrics,
    dark: bool,
    /// The color the strip stands on.
    track: Hsla,
    /// Whether the group has the focus.
    focused: bool,
    /// Which way the strip runs: along the top, or down the side.
    axis: Axis,
}

/// How a tab looks beyond what its file gives it.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one independent way the tab is drawn"
)]
struct Styling {
    /// Picked together with other tabs.
    marked: bool,
    /// Being dragged.
    picked_up: bool,
    /// The color of the tab group the tab is in, which underlines it in the
    /// classic style.
    underline: Option<Hsla>,
    /// How wide the tab was when last drawn.
    width: Option<Pixels>,
    /// The shape of the tab, and whether its group has the focus.
    shape: TabShape,
    focused: bool,
    /// The width the tab is given, at a zoom of one, instead of the width of its name.
    size: Option<f32>,
    /// Whether its name does not fit in that width.
    cut: bool,
    /// How it is drawn when it is pinned.
    pin: Option<Pin>,
}

/// A tab of an editor, with what its label and look depend on.
struct Tab {
    group: GroupId,
    index: usize,
    key: TabKey,
    /// What a drag of the tab carries.
    carried: Vec<TabKey>,
    editor: Entity<EditorView>,
    path: Option<PathBuf>,
    hint: Option<SharedString>,
    is_active: bool,
    dirty: bool,
    /// The rest of the file is still being read.
    loading: bool,
    styling: Styling,
}

/// What the tab of a view that has no file, such as the settings, depends on.
struct ViewTab {
    group: GroupId,
    index: usize,
    key: TabKey,
    carried: Vec<TabKey>,
    /// What a todo list or a drawing is called, with its icon.
    label: Option<(SharedString, Lucide)>,
    /// Whether the request of a request tab changed since it was saved.
    dirty: bool,
    is_active: bool,
    styling: Styling,
}

/// What a strip draws, in order, and what each of it is.
struct Children {
    elements: Vec<AnyElement>,
    kinds: Vec<Kind>,
}

/// What the tabs of a group are drawn from: for each, its editor, path and
/// the folder that tells it from a namesake.
struct Sources {
    editors: Vec<Option<Entity<EditorView>>>,
    paths: Vec<Option<PathBuf>>,
    hints: Vec<Option<SharedString>>,
}

impl Sources {
    fn of(workspace: &Workspace, data: &Group<TabKey>, cx: &Context<Workspace>) -> Self {
        let editors: Vec<_> = data
            .tabs
            .iter()
            .map(|key| workspace.editor_for(*key).cloned())
            .collect();
        let paths: Vec<Option<PathBuf>> = editors
            .iter()
            .map(|editor| {
                let editor = editor.as_ref()?;
                editor.read(cx).path().map(Path::to_path_buf)
            })
            .collect();
        let hints = disambiguation_hints(&paths);
        Self {
            editors,
            paths,
            hints,
        }
    }
}

/// The labels of the tab groups and the tabs of `group`, in strip order.
fn strip_children(
    workspace: &Workspace,
    group: GroupId,
    (sources, plan): (&Sources, &Plan),
    look: Look,
    cx: &mut Context<Workspace>,
) -> Children {
    let mut children = Children {
        elements: Vec::new(),
        kinds: Vec::new(),
    };
    let Some(data) = workspace.group(group) else {
        return children;
    };
    let mut placed = 0;
    for entry in data.tab_groups.entries() {
        let (element, kind) = match entry {
            Entry::Label(id) => label_child(workspace, group, id, look, cx),
            Entry::Tab(index) => Some(tab_child(workspace, data, (sources, plan), index, look, cx)),
        }
        .unzip();
        let (Some(element), Some(kind)) = (element, kind) else {
            continue;
        };
        // In a strip that wraps every child stands in a row of its own height, and a break goes
        // before the one that starts each row after the first.
        if let Some(row) = plan.row() {
            if plan.breaks_before(placed) {
                children.elements.push(row_break());
                children.kinds.push(Kind::Break);
            }
            children.elements.push(in_row(element, row));
        } else {
            children.elements.push(element);
        }
        children.kinds.push(kind);
        placed += 1;
    }
    children
}

/// The line break that starts a row of a strip that wraps: a child as wide as the strip and no
/// taller than a line, so that what follows goes below.
fn row_break() -> AnyElement {
    div().w_full().h_0().flex_none().into_any_element()
}

/// `element` in a row `row` pixels high, at a zoom of one, with what it holds in the middle of it.
fn in_row(element: AnyElement, row: f32) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(crisp(row))
        .child(element)
        .into_any_element()
}

/// The label that starts tab group `id` of `group`, and what it is.
fn label_child(
    workspace: &Workspace,
    group: GroupId,
    id: TabGroupId,
    look: Look,
    cx: &mut Context<Workspace>,
) -> Option<(AnyElement, Kind)> {
    let data = workspace.group(group)?;
    let (tab_group, span) = (data.tab_groups.get(id)?, data.tab_groups.span(id)?);
    let color = palette::color(tab_group.color, look.dark);
    let label = Label {
        group,
        id,
        name: SharedString::from(tab_group.name.clone()),
        color,
        ink: palette::ink_on(color),
        collapsed: tab_group.collapsed,
        count: span.len(),
        icon: tab_group.icon.map(icons::lucide),
        locked: tab_group.locked,
        input: workspace.tab_group_input(group, id).cloned(),
        width: workspace
            .tab_strip(group)
            .and_then(|strip| strip.label_width(id)),
        metrics: look.metrics,
        capsule: if look.axis == Axis::Vertical {
            Capsule::card(look.track, color)
        } else {
            Capsule::new(look.track, color)
        },
        listed: look.axis == Axis::Vertical,
    };
    let kind = Kind::Label {
        group: id,
        tabs: span,
    };
    Some((label.render(cx), kind))
}

/// The tab at `index` of `data`, framed in the capsule of its tab group
/// when it is in one, and what it is.
fn tab_child(
    workspace: &Workspace,
    data: &Group<TabKey>,
    (sources, plan): (&Sources, &Plan),
    index: usize,
    look: Look,
    cx: &mut Context<Workspace>,
) -> (AnyElement, Kind) {
    let (group, key) = (data.id, data.tabs[index]);
    let listed = look.axis == Axis::Vertical;
    let tab_group = data.tab_groups.of(index);
    let color = tab_group
        .and_then(|id| data.tab_groups.get(id))
        .map(|tab_group| palette::color(tab_group.color, look.dark));
    let styling = tab_styling(workspace, (data, index), (plan, look), color, cx);
    let is_active = index == data.active;
    let carried = workspace.drag_keys(key);
    let element = match &sources.editors[index] {
        Some(editor) => render_tab(
            Tab {
                group,
                index,
                key,
                carried,
                dirty: is_dirty(editor, cx),
                loading: editor.read(cx).is_reading(),
                path: sources.paths[index].clone(),
                hint: sources.hints[index].clone(),
                is_active,
                editor: editor.clone(),
                styling,
            },
            cx,
        )
        .into_any_element(),
        None => render_other_tab(
            workspace,
            ViewTab {
                group,
                index,
                key,
                carried,
                label: workspace.other_tab_label(key, cx),
                dirty: workspace.other_tab_is_dirty(key, cx),
                is_active,
                styling,
            },
            cx,
        ),
    };
    if listed {
        let kind = Kind::Tab {
            index,
            group: tab_group,
        };
        let element = before_unpinned(element, data, index, true);
        let card = tab_group.zip(color).map(|(id, color)| side::Card {
            capsule: Capsule::card(look.track, color),
            last: data
                .tab_groups
                .span(id)
                .is_some_and(|span| span.end == index + 1),
        });
        return (side::row(element, card), kind);
    }
    let seat = match tab_group {
        Some(id) => Seat::Inside {
            last: data
                .tab_groups
                .span(id)
                .is_some_and(|span| span.end == index + 1),
        },
        None => Seat::Outside,
    };
    let capsule = color.map(|color| Capsule::new(look.track, color));
    let element = before_unpinned(element, data, index, false);
    let element = match look.metrics.mark {
        Mark::Underline => element,
        Mark::Capsule => frame_element(
            div().flex().flex_none().items_center(),
            seat,
            capsule,
            &look.metrics,
            0.0,
        )
        .child(element)
        .into_any_element(),
    };
    (
        element,
        Kind::Tab {
            index,
            group: tab_group,
        },
    )
}

/// How the tab at `index` of `data` is drawn, in the `color` of its tab group when it has one.
fn tab_styling(
    workspace: &Workspace,
    (data, index): (&Group<TabKey>, usize),
    (plan, look): (&Plan, Look),
    color: Option<Hsla>,
    cx: &App,
) -> Styling {
    let (group, key) = (data.id, data.tabs[index]);
    let listed = look.axis == Axis::Vertical;
    let pin = pin_of(data, index, look, cx);
    let compact = pin == Some(Pin::Compact);
    let shape = if listed {
        TabShape::Row
    } else {
        look.style.shape()
    };
    Styling {
        marked: workspace.is_marked(key),
        picked_up: workspace.is_picked_up(key),
        underline: color.filter(|_| !listed && look.metrics.mark == Mark::Underline),
        width: workspace
            .tab_strip(group)
            .and_then(|strip| strip.tab_width(index)),
        shape,
        focused: look.focused,
        size: if compact {
            Some(compact_width(shape))
        } else {
            plan.size(index)
        },
        // A compact tab shows no name, so its tip always says it.
        cut: compact || plan.is_cut(index),
        pin,
    }
}

/// How the tab at `index` of `data` is drawn when it is pinned: with its name in a list down the
/// side and with the setting on `normal`, as its icon alone otherwise.
fn pin_of(data: &Group<TabKey>, index: usize, look: Look, cx: &App) -> Option<Pin> {
    if !data.is_pinned(index) {
        return None;
    }
    let full =
        look.axis == Axis::Vertical || settings::pinned_tab_size(cx) == PinnedTabSize::Normal;
    Some(if full { Pin::Full } else { Pin::Compact })
}

/// The room after the last pinned tab, which sets the pinned ones apart from the rest.
const PINNED_GAP: f32 = 6.0;

/// `element`, the tab at `index` of `data`, with room after it when it is the last pinned tab and
/// others follow, down the list when `listed` and along the strip otherwise.
fn before_unpinned(
    element: AnyElement,
    data: &Group<TabKey>,
    index: usize,
    listed: bool,
) -> AnyElement {
    if index + 1 != data.pinned_len() || data.pinned_len() == data.tabs.len() {
        return element;
    }
    if listed {
        div()
            .w_full()
            .pb(zoomed(PINNED_GAP))
            .child(element)
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_none()
            .items_center()
            .mr(zoomed(PINNED_GAP))
            .child(element)
            .into_any_element()
    }
}

/// The tab strip of `group` with the buttons for its active tab. With
/// several groups, the focused one has a line along its top in the classic
/// style; in the pill style its selected pill rings.
pub(crate) fn render(
    workspace: &Workspace,
    group: GroupId,
    window: &Window,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(data) = workspace.group(group) else {
        return div().into_any_element();
    };
    let style = settings::tab_style(cx);
    let focused = workspace.focused_group() == group;
    let look = Look {
        style,
        metrics: style.metrics(),
        dark: theme.is_dark(),
        track: theme.tab_bar,
        focused,
        axis: Axis::Horizontal,
    };
    let metrics = look.metrics;
    let marked = workspace.group_count() > 1 && focused && metrics.focus_line;
    let strip = workspace.tab_strip(group);
    let sources = Sources::of(workspace, data, cx);
    let plan = Plan::of(workspace, data, &sources, (look, strip), window, cx);
    let Children { elements, kinds } =
        strip_children(workspace, group, (&sources, &plan), look, cx);
    // A strip that wraps has its rows as far apart as they are tall.
    let pitch = plan.row().map(|row| crisp(row).as_f32());
    if let Some(strip) = strip {
        strip.set_layout(
            Axis::Horizontal,
            kinds,
            (data.tabs.len(), data.pinned_len()),
            pitch,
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
        drop_bar(bar, color, &metrics)
    });
    let toolbar = toolbar(workspace, group, (&metrics, plan.row()), &theme, cx);
    let id = group.get();
    let rows = strip.map_or(1, TabStrip::rows);
    let frame = if plan.row().is_some() {
        growing_frame()
    } else {
        frame()
    };
    frame
        .id(("tab-bar", id))
        .relative()
        .bg(theme.tab_bar)
        .text_size(zoomed(12.5))
        .when(metrics.ruled, |el| {
            el.border_b(hairline()).border_color(theme.border)
        })
        .child(strip_row(
            strip,
            elements,
            (plan.row(), rows),
            group,
            &look,
            &theme,
            cx,
        ))
        .child(toolbar)
        .children(bar)
        .when(marked, |el| {
            el.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(zoomed(2.0))
                    .bg(theme.primary.opacity(0.85)),
            )
        })
        .into_any_element()
}

/// The scrolling row of tabs, which takes the drops of tabs and tab groups,
/// with fades over the edges that have tabs scrolled out of view behind. A strip that wraps,
/// which has rows of `row` pixels, is as tall as its `rows` and does not scroll or fade.
fn strip_row(
    strip: Option<&TabStrip>,
    children: Vec<AnyElement>,
    (row, rows): (Option<f32>, usize),
    group: GroupId,
    look: &Look,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let metrics = look.metrics;
    let (before, after) = strip.map_or((false, false), |strip| {
        let scroll = strip.scroll();
        style::fades(scroll.offset().x.as_f32(), scroll.max_offset().x.as_f32())
    });
    let tabs = h_flex()
        .id(("tab-strip", group.get()))
        .pl(zoomed(metrics.lead))
        .map(|el| match row {
            Some(_) => el.w_full().flex_wrap(),
            None => el.size_full().overflow_x_scroll(),
        })
        .when_some(strip, |el, strip| el.track_scroll(strip.scroll()))
        .children(children)
        .child(strip_end(group, Axis::Horizontal, row, &metrics, theme, cx));
    let tabs = accept_tab_drops(tabs, group, cx);
    let fade = metrics.fade;
    // The tabs draw the line below the strip themselves, which the fades
    // leave clear.
    let foot = if metrics.ruled { 0.0 } else { BORDER };
    div()
        .relative()
        .flex_1()
        .min_w_0()
        .when(row.is_none(), Styled::h_full)
        // The tabs of a row draw the line under them, but the space after the last one of a row
        // that is not the last has none, so the line runs the width of the strip behind them.
        .when(!metrics.ruled, |el| {
            el.children(row.map(|row| row_lines(row, rows, theme)))
        })
        .child(tabs)
        .when(row.is_none() && fade > 0.0 && before, |el| {
            el.child(edge_fade(Axis::Horizontal, true, fade, foot, look.track))
        })
        .when(row.is_none() && fade > 0.0 && after, |el| {
            el.child(edge_fade(Axis::Horizontal, false, fade, foot, look.track))
        })
}

/// The lines along the foot of each of the first `rows - 1` rows of `row` pixels, across the whole
/// strip, for a strip whose tabs draw their own lines.
fn row_lines(row: f32, rows: usize, theme: &Theme) -> impl IntoElement + use<> {
    div().children((1..rows).map(|below| {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a strip has a few dozen rows at most"
        )]
        let foot = below as f32 * row;
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(crisp(foot) - hairline())
            .h(hairline())
            .bg(theme.border)
    }))
}

/// Lets `strip`, the scrolling row or list of the tabs of `group`, take the
/// drops of tabs and tab groups, and aim them at the gap they would land
/// in: the same for a strip along the top and a list down the side.
fn accept_tab_drops(
    strip: Stateful<Div>,
    group: GroupId,
    cx: &mut Context<Workspace>,
) -> Stateful<Div> {
    strip
        .on_drag_move::<DraggedTab>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                let tab = event.drag(cx).clone();
                let position = event.event.position;
                this.drag_tab_over_strip(&tab, group, event.bounds, position, cx);
            },
        ))
        .on_drag_move::<DraggedTabGroup>(cx.listener(
            move |this, event: &DragMoveEvent<DraggedTabGroup>, _, cx| {
                let dragged = event.drag(cx).clone();
                let position = event.event.position;
                this.drag_tab_group_over_strip(&dragged, group, event.bounds, position, cx);
            },
        ))
        .on_drop(cx.listener(move |this, tab: &DraggedTab, window, cx| {
            this.drop_tab_on_strip(tab, group, window, cx);
        }))
        .on_drop(
            cx.listener(move |this, dragged: &DraggedTabGroup, window, cx| {
                this.drop_tab_group_on_strip(dragged, group, window, cx);
            }),
        )
}

/// The angle of a gradient that runs from the start or the end of a strip
/// toward the middle. Angles run clockwise from the top: a quarter turn
/// fades toward the right, three quarters toward the left, and a half turn
/// toward the bottom.
fn fade_angle(axis: Axis, start: bool) -> f32 {
    match (axis, start) {
        (Axis::Horizontal, true) => 90.0,
        (Axis::Horizontal, false) => 270.0,
        (Axis::Vertical, true) => 180.0,
        (Axis::Vertical, false) => 0.0,
    }
}

/// A gradient from the strip's color to nothing over an edge of the strip,
/// where tabs run out of view: its left or right edge along a row, its top
/// or bottom one down a list. A row's fade stops `foot` pixels short of its
/// foot, which is where the line under the tabs runs.
fn edge_fade(axis: Axis, start: bool, size: f32, foot: f32, track: Hsla) -> impl IntoElement {
    let fade = div().absolute().bg(linear_gradient(
        fade_angle(axis, start),
        linear_color_stop(track, 0.0),
        linear_color_stop(track.opacity(0.0), 1.0),
    ));
    match axis {
        Axis::Horizontal => fade
            .top_0()
            .bottom(px(foot))
            .w(zoomed(size))
            .when(start, Styled::left_0)
            .when(!start, Styled::right_0),
        Axis::Vertical => fade
            .left_0()
            .right_0()
            .h(zoomed(size))
            .when(start, Styled::top_0)
            .when(!start, Styled::bottom_0),
    }
}

/// The bar that shows where a dragged tab or tab group would land, in its row and `bar.at`
/// pixels from the strip's left edge: a line with rounded ends, in a soft glow of the same color
/// where the style has one.
fn drop_bar(bar: DropBar, color: Hsla, metrics: &Metrics) -> impl IntoElement {
    let width = metrics.glow.max(BAR_WIDTH);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a strip has a few dozen rows at most"
    )]
    let top = bar.row as f32 * metrics.row() + metrics.drop_inset;
    div()
        .absolute()
        .top(zoomed(top))
        .h(zoomed(metrics.row() - 2.0 * metrics.drop_inset))
        .left(px(bar.at) - zoomed(width) / 2.0)
        .w(zoomed(width))
        .flex()
        .justify_center()
        .rounded_full()
        .when(metrics.glow > 0.0, |el| el.bg(color.opacity(0.22)))
        .child(div().h_full().w(zoomed(BAR_WIDTH)).rounded_full().bg(color))
}

/// The empty stretch after the last tab, where a file dropped opens in the
/// group and a double click opens a new Untitled file.
fn strip_end(
    group: GroupId,
    axis: Axis,
    row: Option<f32>,
    metrics: &Metrics,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let highlight = theme.list_active.opacity(0.5);
    let end = div()
        .id(("tab-strip-end", group.get()))
        .flex_1()
        .when(axis == Axis::Horizontal, |el| {
            el.min_w(zoomed(metrics.lead))
                .map(|el| match row {
                    Some(row) => el.h(crisp(row)),
                    None => el.h_full(),
                })
                .when(!metrics.ruled, |el| {
                    el.border_b(hairline()).border_color(theme.border)
                })
        })
        .when(axis == Axis::Vertical, |el| {
            el.min_h(zoomed(metrics.lead)).w_full()
        })
        .drag_over::<DraggedFile>(move |style, _, _, _| style.bg(highlight))
        .on_drop(cx.listener(move |this, file: &DraggedFile, window, cx| {
            this.open_files_in(vec![file.path.clone()], group, window, cx);
        }))
        .on_drop(cx.listener(move |this, paths: &ExternalPaths, window, cx| {
            let files = this.open_dropped_folders(paths.paths(), window, cx);
            this.open_files_in(files, group, window, cx);
        }));
    // A double click here opens a new Untitled file.
    open_on_double_click(end, group, cx)
}

/// Buttons at the right end of a tab bar for the group's active file. In a strip that wraps, with
/// rows of `row` pixels, they stay by the first row.
pub(super) fn toolbar(
    workspace: &Workspace,
    group: GroupId,
    (metrics, row): (&Metrics, Option<f32>),
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let editor = workspace.group_editor(group);
    let tracked = editor.is_some_and(|editor| workspace.has_git_base(editor));
    let comparing = editor.is_some_and(|editor| workspace.diff_of(editor, cx).is_some());
    let id = group.get();
    h_flex()
        .flex_none()
        .map(|el| match row {
            Some(row) => el.h(crisp(row)).self_start(),
            None => el.h_full(),
        })
        .pr(top_bar::inset())
        .gap_0p5()
        .when(!metrics.ruled, |el| {
            el.border_b(hairline()).border_color(theme.border)
        })
        .when(tracked, |el| {
            let tip = if comparing {
                "Close Changes"
            } else {
                "Open Changes"
            };
            el.child(
                tool_button(("open-changes", id), Lucide::GitCompare, comparing)
                    .tooltip(tip)
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenChanges), cx)),
            )
        })
        .child(
            tool_button(("split-editor", id), Lucide::Columns2, false)
                .tooltip(with_shortcut("Split Editor Right", &SplitRight, cx))
                .on_click(|_, window, cx| window.dispatch_action(Box::new(SplitRight), cx)),
        )
}

fn tool_button(id: (&'static str, u32), icon: Lucide, active: bool) -> IconButton {
    IconButton::new(id, icon)
        .size(FieldSize::Small)
        .toggled(active)
}

/// What a click on a tab does: with the secondary modifier it picks the tab
/// along with others, else it shows the tab alone.
fn click_tab(
    group: GroupId,
    index: usize,
    key: TabKey,
) -> impl Fn(&mut Workspace, &ClickEvent, &mut Window, &mut Context<Workspace>) + 'static {
    move |this, event, window, cx| {
        if !event.standard_click() {
            return;
        }
        if event.modifiers().secondary(cx) {
            this.toggle_mark(group, key, cx);
        } else {
            this.clear_marks(cx);
            this.activate_tab(group, index, window, cx);
        }
    }
}

fn render_tab(tab: Tab, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let Tab {
        group,
        index,
        key,
        carried,
        editor,
        path,
        hint,
        is_active,
        dirty,
        loading,
        styling,
    } = tab;
    let name = file_name(path.as_deref());
    let full = cut_tip(&name, hint.as_ref());
    let icon = tab_icon(
        path.as_deref()
            .map_or_else(FileIcon::generic, |path| FileIcon::of_path(path, cx)),
        Lucide::File,
        styling,
        cx,
    );
    let close_editor = editor.clone();
    let label = name.clone();
    let menu = TabMenu {
        workspace: cx.entity().downgrade(),
        editor,
        path,
        key,
    };
    let click = click_tab(group, index, key);

    TabItem::new((SharedString::from(format!("tab-{}", group.get())), index))
        .label(name)
        .hint(hint)
        .selected(is_active)
        .dirty(dirty)
        .busy(loading)
        .map(|tab| apply(tab, styling, icon, &full))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            click(this, event, window, cx);
        }))
        .on_close(cx.listener(move |this, (), window, cx| {
            this.close_item(&close_editor, window, cx);
        }))
        .on_drag(
            DraggedTab {
                group,
                key,
                keys: carried,
                label,
                width: styling.width,
            },
            drag_chip(cx),
        )
        .context_menu(move |_, cx| menu.build(cx))
}

/// The name and icon of the tab of a view that has no file, and what its element is identified
/// by, from which view it is; `label` is what a todo list, a drawing, a request or a page is
/// called, with its icon.
fn view_tab_parts(
    key: TabKey,
    label: Option<(SharedString, Lucide)>,
) -> (SharedString, Lucide, &'static str) {
    match key {
        TabKey::Commits => ("Commits".into(), Lucide::GitGraph, "commits-tab"),
        TabKey::Shortcuts => (
            "Keyboard Shortcuts".into(),
            Lucide::Keyboard,
            "shortcuts-tab",
        ),
        TabKey::Scratch(_) => {
            let (name, icon) = label.unwrap_or(("Scratchpad".into(), Lucide::NotebookPen));
            (name, icon, "scratch-tab")
        }
        TabKey::Request(_) => {
            let (name, icon) = label.unwrap_or(("Request".into(), Lucide::SendHorizontal));
            (name, icon, "request-tab")
        }
        TabKey::Extension(_) | TabKey::Page(_) => {
            let (name, icon) = label.unwrap_or(("Extension".into(), Lucide::Blocks));
            (name, icon, "extension-tab")
        }
        TabKey::Settings | TabKey::Editor(_) | TabKey::Browser(_) => {
            ("Settings".into(), Lucide::Settings, "settings-tab")
        }
    }
}

/// The tab of a view that has no file: its name, its icon and what closing it does depend on
/// which view it is.
fn render_view_tab(tab: ViewTab, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let ViewTab {
        group,
        index,
        key,
        carried,
        label,
        dirty,
        is_active,
        styling,
    } = tab;
    let (name, icon, id) = view_tab_parts(key, label);
    let label: SharedString = name;
    // Todo lists and drawings come in numbers, so the id tells them apart.
    let element_id = match key {
        TabKey::Scratch(entity)
        | TabKey::Request(entity)
        | TabKey::Extension(entity)
        | TabKey::Page(entity) => entity.as_u64(),
        _ => u64::from(group.get()),
    };
    let shown = tab_icon(FileIcon::plain(icon), icon, styling, cx);
    let click = click_tab(group, index, key);
    TabItem::new((id, element_id))
        .label(label.clone())
        .selected(is_active)
        .dirty(dirty)
        .map(|tab| apply(tab, styling, shown, &label))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            click(this, event, window, cx);
        }))
        .on_close(cx.listener(move |this, (), window, cx| match key {
            TabKey::Commits => this.close_commit_graph(window, cx),
            TabKey::Shortcuts => this.close_shortcuts(window, cx),
            TabKey::Scratch(entity) => this.close_scratch(entity, window, cx),
            TabKey::Request(entity) => this.close_request_asking(entity, window, cx),
            TabKey::Extension(entity) => this.close_extension_page(entity, window, cx),
            TabKey::Page(entity) => this.close_surface_asking(entity, window, cx),
            TabKey::Settings | TabKey::Editor(_) | TabKey::Browser(_) => {
                this.close_settings(window, cx);
            }
        }))
        .on_drag(
            DraggedTab {
                group,
                key,
                keys: carried,
                label,
                width: styling.width,
            },
            drag_chip(cx),
        )
}

/// The tab of a view that is not a file: a web page, or one of the views of the workspace.
fn render_other_tab(
    workspace: &Workspace,
    tab: ViewTab,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    match workspace.browser_for(tab.key) {
        Some(view) => render_browser_tab(tab, view, cx).into_any_element(),
        None => render_view_tab(tab, cx).into_any_element(),
    }
}

/// The tab of a web page: its title, with its icon in front, or a spinner while it loads.
fn render_browser_tab(
    tab: ViewTab,
    view: &Entity<BrowserView>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let ViewTab {
        group,
        index,
        key,
        carried,
        is_active,
        styling,
        ..
    } = tab;
    let (title, favicon, loading) = {
        let page = view.read(cx);
        (
            SharedString::from(page.title()),
            page.favicon().cloned(),
            page.is_loading(),
        )
    };
    let shown = tab_icon(FileIcon::plain(Lucide::Globe), Lucide::Globe, styling, cx);
    let click = click_tab(group, index, key);
    let id = view.entity_id();
    TabItem::new(("browser-tab", id.as_u64()))
        .label(title.clone())
        .selected(is_active)
        .map(|tab| apply(tab, styling, shown, &title))
        .favicon(favicon)
        .busy(loading)
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            click(this, event, window, cx);
        }))
        .on_close(cx.listener(move |this, (), window, cx| {
            this.close_browser(id, window, cx);
        }))
        .on_drag(
            DraggedTab {
                group,
                key,
                keys: carried,
                label: title,
                width: styling.width,
            },
            drag_chip(cx),
        )
}

/// Gives a tab the looks of a [`Styling`], and `icon` before the name. A tab whose name does not
/// fit its width has a tip that says it whole, as `full`.
fn apply(tab: TabItem, styling: Styling, icon: Option<FileIcon>, full: &SharedString) -> TabItem {
    tab.shape(styling.shape)
        .focused(styling.focused)
        .marked(styling.marked)
        .underline(styling.underline)
        .width(styling.size)
        .pinned(styling.pin)
        .when(styling.cut, |tab| tab.tip(full.clone()))
        .when_some(icon, TabItem::file_icon)
        .when(styling.picked_up, |tab| tab.opacity(PICKED_UP_OPACITY))
}

/// What the tip of a tab that is cut short says: its name, with the note that tells it from a
/// namesake.
fn cut_tip(name: &SharedString, hint: Option<&SharedString>) -> SharedString {
    match hint {
        Some(hint) => format!("{name} — {hint}").into(),
        None => name.clone(),
    }
}

/// What the tab at `index` of `data` is called, and the note that tells it from a namesake: what
/// its width depends on.
fn tab_name(
    workspace: &Workspace,
    data: &Group<TabKey>,
    sources: &Sources,
    index: usize,
    cx: &App,
) -> (SharedString, Option<SharedString>) {
    let key = data.tabs[index];
    if sources.editors[index].is_some() {
        return (
            file_name(sources.paths[index].as_deref()),
            sources.hints[index].clone(),
        );
    }
    if let Some(view) = workspace.browser_for(key) {
        return (SharedString::from(view.read(cx).title()), None);
    }
    let (name, _, _) = view_tab_parts(key, workspace.other_tab_label(key, cx));
    (name, None)
}

/// The icon a tab wears before its name. With file icons on every tab has
/// one, in the hue of its language; with them off only pills have, and the
/// same one everywhere, as they did before there were file icons.
fn tab_icon(icon: FileIcon, generic: Lucide, styling: Styling, cx: &App) -> Option<FileIcon> {
    // A compact pinned tab is its icon, so it has one whatever else is set.
    (settings::file_icons(cx)
        || matches!(styling.shape, TabShape::Pill | TabShape::Row)
        || styling.pin == Some(Pin::Compact))
    .then(|| file_icons::shown(icon, generic, cx))
}

/// Makes the preview that follows the pointer while a tab is dragged, and
/// notes which tab it is so the strip can dim it where it is.
fn drag_chip(
    cx: &mut Context<Workspace>,
) -> impl Fn(&DraggedTab, vireo_ui::gpui::Point<Pixels>, &mut Window, &mut App) -> Entity<TabChip>
+ 'static {
    let workspace = cx.entity().downgrade();
    move |tab, _, _, cx| {
        let key = tab.key;
        let _ = workspace.update(cx, |this, cx| this.pick_up_tab(key, cx));
        cx.new(|_| TabChip::new(tab))
    }
}

// Tabs that share a file name get the nearest differing parent directory
// as a hint, so `src/mod.rs` and `tests/mod.rs` can be told apart.
fn disambiguation_hints(paths: &[Option<PathBuf>]) -> Vec<Option<SharedString>> {
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, path) in paths.iter().enumerate() {
        if let Some(name) = path.as_deref().and_then(Path::file_name) {
            by_name
                .entry(name.to_string_lossy().into_owned())
                .or_default()
                .push(index);
        }
    }
    let mut hints = vec![None; paths.len()];
    for indices in by_name.values().filter(|indices| indices.len() > 1) {
        for &index in indices {
            let parent = paths[index]
                .as_deref()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .map(|name| SharedString::from(name.to_string_lossy().into_owned()));
            hints[index] = parent;
        }
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fades_run_from_the_edge_they_sit_on() {
        // Rows and lists, start and end, all point away from their edge.
        assert!((fade_angle(Axis::Horizontal, true) - 90.0).abs() < f32::EPSILON);
        assert!((fade_angle(Axis::Horizontal, false) - 270.0).abs() < f32::EPSILON);
        assert!((fade_angle(Axis::Vertical, true) - 180.0).abs() < f32::EPSILON);
        assert!(fade_angle(Axis::Vertical, false).abs() < f32::EPSILON);
    }

    #[test]
    fn only_duplicate_names_get_a_hint() {
        let paths = vec![
            Some(PathBuf::from("/p/src/mod.rs")),
            Some(PathBuf::from("/p/tests/mod.rs")),
            Some(PathBuf::from("/p/src/main.rs")),
            None,
        ];
        let hints = disambiguation_hints(&paths);
        assert_eq!(hints[0].as_deref(), Some("src"));
        assert_eq!(hints[1].as_deref(), Some("tests"));
        assert_eq!(hints[2], None);
        assert_eq!(hints[3], None);
    }
}
