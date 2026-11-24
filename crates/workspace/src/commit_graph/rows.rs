//! The rows of the list: the message with the branches and tags at its commit, then columns for
//! the author, the age and the id, which line up from row to row.

use std::ops::Range;
use std::time::{SystemTime, UNIX_EPOCH};

use vireo_git::{GraphCommit, GraphRef, PALETTE, RefKind};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::ContextMenuExt as _;
use vireo_ui::tip::{Tip, Tipped};
use vireo_ui::{ActiveVireoTheme as _, color};

use super::CommitGraph;
use super::menu;
use crate::local_history::ago;

/// Where the content of a row starts: the padding of a list row and its border.
pub(super) const ROW_INSET: f32 = FieldSize::Medium.inset() + 1.0;

/// Space between the columns.
const COLUMN_GAP: f32 = 14.0;
const AUTHOR_WIDTH: f32 = 128.0;
const DATE_WIDTH: f32 = 84.0;
const ID_WIDTH: f32 = 60.0;

/// The most branches and tags drawn before a commit's message; the rest are counted.
const MAX_BADGES: usize = 3;
/// The widest a badge grows before its name is cut short.
const BADGE_MAX_WIDTH: f32 = 150.0;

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

    /// The titles of the columns, over the list.
    pub(super) fn render_columns(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.border);
        let graph = self.lanes.borrow().column_width();
        let title = |text: &'static str, width: f32| {
            div()
                .flex_none()
                .w(px(width))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(text)
        };
        h_flex()
            .flex_none()
            .h(px(24.0))
            .px(px(ROW_INSET))
            .gap(px(COLUMN_GAP))
            .items_center()
            .border_b_1()
            .border_color(border.opacity(0.6))
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .child(title("Graph", graph))
            .child(div().flex_1().min_w_0().child("Message"))
            .child(title("Author", AUTHOR_WIDTH))
            .child(title("Date", DATE_WIDTH).text_right())
            .child(title("Commit", ID_WIDTH).text_right())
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

/// Seconds since the Unix epoch, as of now.
pub(super) fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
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
    /// Seconds since the Unix epoch, as of this frame.
    now: u64,
    is_head: bool,
}

/// The row's cells, which fill the label of its list row.
fn row_content(row: &Row<'_>, cx: &Context<CommitGraph>) -> AnyElement {
    let theme = cx.theme();
    let (muted, mono) = (theme.muted_foreground, theme.mono_font_family.clone());
    let commit = row.commit;
    let age = ago(row.now, u64::try_from(commit.time).unwrap_or(0));
    let cell = |text: String, width: f32| {
        div()
            .flex_none()
            .w(px(width))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_color(muted)
            .child(text)
    };
    h_flex()
        .w_full()
        .min_w_0()
        .gap(px(COLUMN_GAP))
        .items_center()
        .text_size(px(12.5))
        .child(div().flex_none().w(px(row.graph)))
        .child(message_cell(row, &age, cx))
        .child(cell(commit.author.clone(), AUTHOR_WIDTH))
        .child(cell(age.clone(), DATE_WIDTH).text_right())
        .child(
            cell(commit.short_id.clone(), ID_WIDTH)
                .text_right()
                .font_family(mono)
                .text_size(px(12.0)),
        )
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
    let message = div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(commit.subject.clone());
    let cell = div()
        .id(("commit-message", row.index))
        .flex_1()
        .min_w_0()
        .child(
            h_flex()
                .gap(px(6.0))
                .items_center()
                .min_w_0()
                .children(badges)
                .children(more)
                .child(message),
        );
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
        .flex_none()
        .max_w(px(BADGE_MAX_WIDTH))
        .h(px(18.0))
        .px(px(6.0))
        .gap(px(3.0))
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(edge)
        .bg(background)
        .text_color(ink)
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .child(Icon::new(icon).with_size(px(10.0)).flex_none())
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
        .h(px(18.0))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .text_color(theme.muted_foreground)
        .text_size(px(11.0))
        .child(format!("+{count}"));
    Tipped::new(("commit-more-tip", index), Tip::new(names), pill).into_any_element()
}
