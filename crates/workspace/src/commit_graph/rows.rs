//! The rows of the list: the message with the branches and tags at its commit, then columns for
//! the author, the age and the id, which line up from row to row.

use std::ops::Range;

use vireo_git::{GraphCommit, GraphRef, PALETTE, RefKind};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled, Window, div, px, relative,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::ContextMenuExt as _;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::zoom::{self, zoomed};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::CommitGraph;
use super::columns::{COLUMN_GAP, TITLE_SIZE, right_aligned, text};
use super::menu;
use crate::local_history::{ago, now_seconds};
use crate::view_state::CommitColumn;

/// Where the content of a row starts on screen: the padding of a list row, at the zoom, and its
/// border, which does not zoom.
pub(super) fn row_inset() -> f32 {
    zoom::scale(FieldSize::Medium.inset()) + 1.0
}

/// The least width of the lanes' column that holds the word over it, in the sizes the interface is
/// written in.
const GRAPH_TITLE_WIDTH: f32 = 40.0;

/// What heads the column of the lanes: the word, once the column is wide enough to show it whole
/// rather than cut off, and nothing over a column of a lane or two.
fn graph_title(width: f32) -> &'static str {
    if width >= GRAPH_TITLE_WIDTH {
        "Graph"
    } else {
        ""
    }
}

/// The most branches and tags drawn before a commit's message; the rest are counted.
const MAX_BADGES: usize = 3;
/// The widest a badge grows before its name is cut short.
const BADGE_MAX_WIDTH: f32 = 150.0;
/// The most of the message column the badges take before the message is left with the rest.
const CHIPS_SHARE: f32 = 0.6;
/// The narrowest a badge is squeezed to by a narrow column: its icon and a letter or two.
const BADGE_MIN_WIDTH: f32 = 36.0;

/// Messages at least this long, in characters, may be cut off, and carry a tip.
const TIP_MIN_CHARS: usize = 40;

impl CommitGraph {
    /// The colors the lanes are drawn in, from the theme.
    pub(super) fn lane_colors(cx: &App) -> [Hsla; PALETTE as usize] {
        cx.vireo_theme()
            .graph_colors()
            .lanes()
            .map(|lane| color(lane).into())
    }

    /// The titles of the columns, over the list. Each column after the message has a divider
    /// on its left edge to drag; a right click asks which columns to show.
    pub(super) fn render_columns(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let graph = self.lanes.borrow().column_width();
        let cells: Vec<_> = self
            .shown_columns()
            .into_iter()
            .enumerate()
            .map(|(at, (column, width))| self.column_title(at, column, width, cx))
            .collect();
        h_flex()
            .id("commit-columns")
            .relative()
            .flex_none()
            .h(zoomed(24.0))
            .px(px(row_inset()))
            .gap(zoomed(COLUMN_GAP))
            .items_center()
            .border_b_1()
            .border_color(border.opacity(0.6))
            .text_size(zoomed(TITLE_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(self.measure_header(cx))
            .child(
                div()
                    .flex_none()
                    .w(zoomed(graph))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(graph_title(graph)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child("Message"),
            )
            .children(cells)
            .context_menu(self.columns_menu(cx))
    }

    /// The rows of the list in `range`.
    pub(super) fn render_rows(
        &self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = Self::lane_colors(cx);
        let focused = self.focus_handle.contains_focused(window, cx);
        let graph = self.lanes.borrow().column_width();
        let columns = self.shown_columns();
        let now = now_seconds();
        let head = self.lanes.borrow().head.and_then(|at| self.commits.get(at));
        let head_id = head.map(|commit| commit.id.clone());
        range
            .filter_map(|index| {
                let commit = self.commits.get(index)?;
                let lane = self
                    .lanes
                    .borrow()
                    .rows
                    .get(index)
                    .map_or(0, |row| usize::from(row.color % PALETTE));
                let row = Row {
                    index,
                    commit,
                    color: colors[lane],
                    selected: self.selected == Some(index),
                    focused,
                    graph,
                    columns: &columns,
                    now,
                    is_head: head_id.as_deref() == Some(commit.id.as_str()),
                };
                Some(Self::render_row(&row, cx))
            })
            .collect()
    }

    fn render_row(row: &Row<'_>, cx: &mut Context<Self>) -> AnyElement {
        let (index, commit) = (row.index, row.commit);
        let view = cx.entity().downgrade();
        let menu_commit = commit.clone();
        let (is_head, message_index) = (row.is_head, index);
        ListRow::new(("commit-row", index))
            .size(FieldSize::Medium)
            .selected(row.selected)
            .focused(row.focused)
            .w_full()
            .label(row_content(row, cx))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select(index, cx);
                window.focus(&this.focus_handle, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.select(message_index, cx);
                    window.focus(&this.focus_handle, cx);
                }),
            )
            .context_menu(move |_, _| menu::build(&view, &menu_commit, index, is_head))
            .into_any_element()
    }
}

/// What a row needs to be drawn.
struct Row<'a> {
    index: usize,
    commit: &'a GraphCommit,
    /// The color of the commit's lane, which its branch badges take.
    color: Hsla,
    selected: bool,
    focused: bool,
    /// Width of the column the lanes are drawn in.
    graph: f32,
    /// The columns after the message, with their widths.
    columns: &'a [(CommitColumn, f32)],
    /// Seconds since the Unix epoch, as of this frame.
    now: u64,
    is_head: bool,
}

/// The row's cells, which fill the label of its list row.
fn row_content(row: &Row<'_>, cx: &Context<CommitGraph>) -> AnyElement {
    let theme = cx.theme();
    let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
    let age = ago(row.now, u64::try_from(row.commit.time).unwrap_or(0));
    let cells = row.columns.iter().map(|&(column, width)| {
        let cell = div()
            .flex_none()
            .w(zoomed(width))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_color(muted)
            .when(right_aligned(column), Styled::text_right)
            .child(text(column, row.commit, row.now));
        if column == CommitColumn::Id {
            cell.font_family(mono.clone()).text_size(zoomed(12.0))
        } else {
            cell
        }
    });
    h_flex()
        .w_full()
        .min_w_0()
        .gap(zoomed(COLUMN_GAP))
        .items_center()
        .text_size(zoomed(12.5))
        .child(div().flex_none().w(zoomed(row.graph)))
        .child(message_cell(row, &age, cx))
        .children(cells)
        .into_any_element()
}

/// The branches and tags at the commit, then its message, which gives way to them and is cut
/// off with an ellipsis when it is long; its tip then holds it whole.
fn message_cell(row: &Row<'_>, age: &str, cx: &Context<CommitGraph>) -> AnyElement {
    let commit = row.commit;
    let badges = commit
        .refs
        .iter()
        .take(MAX_BADGES)
        .map(|reference| badge(reference, row.color, cx));
    let hidden = commit.refs.len().saturating_sub(MAX_BADGES);
    let more =
        (hidden > 0).then(|| overflow_badge(row.index, hidden, &commit.refs[MAX_BADGES..], cx));
    // The badges are squeezed before the message is, but never take more than their share.
    let chips = h_flex()
        .gap(zoomed(6.0))
        .items_center()
        .min_w_0()
        .flex_shrink(1.0)
        .max_w(relative(CHIPS_SHARE))
        .overflow_hidden()
        .children(badges)
        .children(more);
    let message = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(commit.subject.clone());
    let cell = h_flex()
        .id(("commit-message", row.index))
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .gap(zoomed(6.0))
        .items_center()
        .child(chips)
        .child(message);
    let long = commit.subject.chars().count() >= TIP_MIN_CHARS || !commit.refs.is_empty();
    if long {
        let tip = Tip::new(commit.subject.clone())
            .detail(format!("{} · {} · {age}", commit.author, commit.short_id));
        Tipped::new(("commit-tip", row.index), tip, cell).into_any_element()
    } else {
        cell.into_any_element()
    }
}

/// A pill with the name of a branch or tag. The branch `HEAD` is on is filled; the others are
/// tinted, with the color of the lane for branches, and of the theme's own kind for the rest.
pub(super) fn badge(reference: &GraphRef, lane: Hsla, cx: &Context<CommitGraph>) -> AnyElement {
    let theme = cx.theme();
    let (icon, tone) = match reference.kind {
        RefKind::Head => (IconName::GitCommitHorizontal, theme.primary),
        RefKind::Branch => (IconName::GitBranch, lane),
        RefKind::Remote => (IconName::Cloud, theme.muted_foreground),
        RefKind::Tag => (IconName::Tag, theme.warning),
    };
    let filled = reference.current || reference.kind == RefKind::Head;
    let (background, ink, edge) = if filled {
        (tone, theme.background, tone)
    } else {
        (tone.opacity(0.14), tone, tone.opacity(0.4))
    };
    h_flex()
        .flex_shrink(1.0)
        .min_w(zoomed(BADGE_MIN_WIDTH))
        .max_w(zoomed(BADGE_MAX_WIDTH))
        .overflow_hidden()
        .h(zoomed(18.0))
        .px(zoomed(6.0))
        .gap(zoomed(3.0))
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(edge)
        .bg(background)
        .text_color(ink)
        .text_size(zoomed(11.0))
        .font_weight(FontWeight::MEDIUM)
        .child(Icon::new(icon).with_size(zoomed(10.0)).flex_none())
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(reference.name.clone()),
        )
        .into_any_element()
}

/// `+2`, for the names that did not fit; the rest are in its tip.
fn overflow_badge(
    index: usize,
    count: usize,
    rest: &[GraphRef],
    cx: &Context<CommitGraph>,
) -> AnyElement {
    let theme = cx.theme();
    let names = rest
        .iter()
        .map(|reference| reference.name.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let pill = div()
        .id(("commit-more-refs", index))
        .flex_none()
        .h(zoomed(18.0))
        .px(zoomed(6.0))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .text_color(theme.muted_foreground)
        .text_size(zoomed(11.0))
        .child(format!("+{count}"));
    Tipped::new(("commit-more-tip", index), Tip::new(names), pill).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::lanes::column_width;
    use super::*;

    #[test]
    fn the_word_over_the_lanes_shows_only_where_it_fits() {
        // A history of one or two lanes has less room than the word needs.
        assert_eq!(graph_title(column_width(1)), "");
        assert_eq!(graph_title(column_width(2)), "");
        assert_eq!(graph_title(column_width(4)), "Graph");
    }
}
