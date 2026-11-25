//! The columns after the message: which of them the tab is wide enough for, dragging their
//! dividers to resize them, fitting one to its content, and putting columns away.

use std::collections::HashSet;

use vireo_git::GraphCommit;
use vireo_ui::columns::{Grab, Strip, divider};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled,
    TextRun, Window, canvas, div, font,
};
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::zoom::{self, zoomed};
use vireo_ui::{Press, follow_pointer};

use super::rows::row_inset;
use super::{CommitGraph, CommitGraphEvent};
use crate::local_history::ago;
use crate::view_state::{CommitColumn, CommitColumns};

/// Space between the columns.
pub(super) const COLUMN_GAP: f32 = 14.0;

/// The least the message keeps; the columns that would take more are put away.
const MESSAGE_MIN: f32 = 200.0;

/// Room a fitted column leaves around its widest text.
const FIT_SLACK: f32 = 6.0;

/// Size of the text of a header, and of a row's cells.
pub(super) const TITLE_SIZE: f32 = 11.0;
const TEXT_SIZE: f32 = 12.5;
const ID_SIZE: f32 = 12.0;

/// What a column is called in the header and in the menu.
fn title(column: CommitColumn) -> &'static str {
    match column {
        CommitColumn::Author => "Author",
        CommitColumn::Date => "Date",
        CommitColumn::Id => "Commit",
    }
}

/// What `commit` shows in `column`; `now` is in seconds since the Unix epoch.
pub(super) fn text(column: CommitColumn, commit: &GraphCommit, now: u64) -> String {
    match column {
        CommitColumn::Author => commit.author.clone(),
        CommitColumn::Date => ago(now, u64::try_from(commit.time).unwrap_or(0)),
        CommitColumn::Id => commit.short_id.clone(),
    }
}

/// Whether the text of `column` is set to the right, as numbers are.
pub(super) fn right_aligned(column: CommitColumn) -> bool {
    column != CommitColumn::Author
}

/// The columns to draw, and how wide each is, for a row `available` wide whose lead is `lead`:
/// those the user has not put away, as many as fit, the last of them going first.
pub(super) fn shown(
    columns: &CommitColumns,
    lead: f32,
    available: f32,
) -> Vec<(CommitColumn, f32)> {
    let wanted: Vec<(CommitColumn, f32)> = columns
        .enabled()
        .map(|column| (column, columns.width(column)))
        .collect();
    let widths: Vec<f32> = wanted.iter().map(|(_, width)| *width).collect();
    let strip = strip(lead, available);
    wanted.into_iter().take(strip.fitting(&widths)).collect()
}

fn strip(lead: f32, available: f32) -> Strip {
    Strip {
        lead,
        flexible_min: MESSAGE_MIN,
        gap: COLUMN_GAP,
        available,
    }
}

impl CommitGraph {
    /// The width the rows' content has, as the header was last drawn; zero before that.
    fn content_width(&self) -> f32 {
        zoom::unscale((self.header_width.get() - 2.0 * row_inset()).max(0.0))
    }

    /// The columns drawn after the message, with their widths.
    pub(super) fn shown_columns(&self) -> Vec<(CommitColumn, f32)> {
        let lead = self.lanes.borrow().column_width();
        shown(&self.columns, lead, self.content_width())
    }

    /// Measures the header as it is drawn, and draws again when its width has changed, as
    /// which columns fit depends on it.
    pub(super) fn measure_header(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (width, view) = (self.header_width.clone(), cx.entity().downgrade());
        canvas(
            |_, _, _| (),
            move |bounds, (), _, cx| {
                let now = bounds.size.width.as_f32();
                if (width.get() - now).abs() > 0.5 {
                    width.set(now);
                    let view = view.clone();
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
        )
        .absolute()
        .size_full()
    }

    /// The header cell of a column after the message, with the divider on its left edge.
    pub(super) fn column_title(
        &self,
        at: usize,
        column: CommitColumn,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let hover = cx.theme().foreground;
        let active = self.grab.is_some_and(|(grabbed, _)| grabbed == column);
        let label = div()
            .size_full()
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .when(right_aligned(column), Styled::text_right)
            .child(title(column));
        h_flex()
            .id(("commit-column", at))
            .relative()
            .flex_none()
            .w(zoomed(width))
            .h_full()
            .items_center()
            .hover(|cell| cell.text_color(hover))
            .child(divider(
                ("commit-column-edge", at),
                COLUMN_GAP,
                active,
                cx.listener(move |this, press: &Press, window, cx| {
                    this.press_divider(column, *press, window, cx);
                }),
            ))
            .child(label)
    }

    /// A press on the divider of `column`: a drag starts, a double click fits the column to
    /// what it shows.
    fn press_divider(
        &mut self,
        column: CommitColumn,
        press: Press,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match press {
            Press::Drag => {
                let from = zoom::unscale(window.mouse_position().x.as_f32());
                self.grab = Some((column, Grab::new(from, self.columns.width(column))));
            }
            Press::Reset => {
                self.grab = None;
                self.fit_column(column, window, cx);
            }
        }
        cx.notify();
    }

    /// The most `column` can take in the tab as it is now.
    fn widest(&self, column: CommitColumn) -> f32 {
        let others: Vec<f32> = self
            .shown_columns()
            .into_iter()
            .filter(|(shown, _)| *shown != column)
            .map(|(_, width)| width)
            .collect();
        let limits = column.limits();
        let lead = self.lanes.borrow().column_width();
        strip(lead, self.content_width())
            .room(&others, *limits.start())
            .min(*limits.end())
    }

    /// Sets the width of `column`, within what it can take, and tells the workspace.
    fn set_column_width(&mut self, column: CommitColumn, width: f32, cx: &mut Context<Self>) {
        let least = *column.limits().start();
        let width = width.clamp(least, self.widest(column).max(least));
        if (width - self.columns.width(column)).abs() > f32::EPSILON {
            self.columns.set_width(column, width);
            self.columns_changed(cx);
        }
    }

    fn columns_changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(CommitGraphEvent::ColumnsChanged(self.columns.clone()));
        cx.notify();
    }

    /// Follows the pointer while a divider is dragged; fills the tab.
    pub(super) fn follow_divider(cx: &mut Context<Self>) -> impl IntoElement + use<> {
        follow_pointer(
            cx.entity().downgrade(),
            |this: &mut Self, pointer, _, cx| {
                if let Some((column, grab)) = this.grab {
                    let width = grab.width_at(zoom::unscale(pointer.x.as_f32()), &column.limits());
                    this.set_column_width(column, width, cx);
                }
            },
            |this: &mut Self, cx| {
                this.grab = None;
                cx.notify();
            },
        )
    }

    /// Makes `column` as wide as the widest text it shows, the title included, as far as the
    /// tab allows.
    fn fit_column(&mut self, column: CommitColumn, window: &Window, cx: &mut Context<Self>) {
        let theme = cx.theme();
        let (family, size) = if column == CommitColumn::Id {
            (theme.mono_font_family.clone(), ID_SIZE)
        } else {
            (theme.font_family.clone(), TEXT_SIZE)
        };
        let now = crate::local_history::now_seconds();
        let measure = |label: &str, size: f32| text_width(window, label, size, &family);
        let widest = self
            .commits
            .iter()
            .map(|commit| text(column, commit, now))
            .collect::<HashSet<_>>()
            .iter()
            .map(|label| measure(label, size))
            .fold(measure(title(column), TITLE_SIZE), f32::max);
        self.set_column_width(column, (widest + FIT_SLACK).ceil(), cx);
    }

    /// Puts `column` away, or brings it back.
    fn toggle_column(&mut self, column: CommitColumn, cx: &mut Context<Self>) {
        self.columns.toggle(column);
        self.columns_changed(cx);
    }

    /// Gives the columns their first widths, and brings back those put away.
    fn reset_columns(&mut self, cx: &mut Context<Self>) {
        self.columns = CommitColumns::default();
        self.columns_changed(cx);
    }

    /// The menu of the header: which columns to show.
    pub(super) fn columns_menu(
        &self,
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut vireo_ui::gpui::App) -> Menu + use<> {
        let view = cx.entity().downgrade();
        let hidden = self.columns.hidden.clone();
        move |_, _| {
            let menu = CommitColumn::ALL.into_iter().fold(
                Menu::new().header("Columns"),
                |menu, column| {
                    menu.item(
                        MenuItem::new(title(column))
                            .checked(!hidden.contains(&column))
                            .on_view(&view, move |this, _, cx| this.toggle_column(column, cx)),
                    )
                },
            );
            menu.separator().item(
                MenuItem::new("Reset Column Widths")
                    .icon(IconName::RotateCcw)
                    .on_view(&view, |this, _, cx| this.reset_columns(cx)),
            )
        }
    }
}

/// The width `label` takes at `size` pixels in `family`, as shaped, before the zoom.
fn text_width(window: &Window, label: &str, size: f32, family: &SharedString) -> f32 {
    let run = TextRun {
        len: label.len(),
        font: font(family.clone()),
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(label.to_owned().into(), zoomed(size), &[run], None)
        .width
        .as_f32()
        / zoom::factor()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAD: f32 = 40.0;

    #[test]
    fn a_wide_tab_shows_every_column() {
        let columns = CommitColumns::default();
        let shown = shown(&columns, LEAD, 900.0);
        let names: Vec<_> = shown.iter().map(|(column, _)| *column).collect();
        assert_eq!(names, CommitColumn::ALL);
        assert!((shown[0].1 - 128.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_narrow_tab_gives_up_the_commit_then_the_date_then_the_author() {
        let columns = CommitColumns::default();
        let at = |available| {
            shown(&columns, LEAD, available)
                .into_iter()
                .map(|(column, _)| column)
                .collect::<Vec<_>>()
        };
        // 40 + 200 + 128 + 84 + 60 + four gaps of 14 = 568
        assert_eq!(at(568.0).len(), 3);
        assert_eq!(at(567.0), [CommitColumn::Author, CommitColumn::Date]);
        // Without the commit: 40 + 200 + 128 + 84 + three gaps = 494.
        assert_eq!(at(493.0), [CommitColumn::Author]);
        assert_eq!(at(300.0), Vec::<CommitColumn>::new());
        assert_eq!(at(0.0).len(), 3, "an unmeasured tab shows everything");
    }

    #[test]
    fn a_column_put_away_stays_away_in_a_wide_tab() {
        let mut columns = CommitColumns::default();
        columns.toggle(CommitColumn::Date);
        let names: Vec<_> = shown(&columns, LEAD, 900.0)
            .into_iter()
            .map(|(column, _)| column)
            .collect();
        assert_eq!(names, [CommitColumn::Author, CommitColumn::Id]);
    }

    #[test]
    fn a_column_put_away_makes_room_for_the_ones_after_it() {
        let mut columns = CommitColumns::default();
        columns.toggle(CommitColumn::Author);
        // 40 + 200 + 84 + 60 + three gaps = 426 holds the date and the commit.
        assert_eq!(shown(&columns, LEAD, 426.0).len(), 2);
        assert_eq!(shown(&columns, LEAD, 425.0).len(), 1);
    }

    #[test]
    fn wider_columns_are_given_up_sooner() {
        let mut columns = CommitColumns::default();
        columns.set_width(CommitColumn::Author, 300.0);
        assert_eq!(shown(&columns, LEAD, 568.0).len(), 1);
    }

    #[test]
    fn the_cells_of_a_column_follow_its_kind() {
        let commit = GraphCommit {
            id: "abcdef0123".into(),
            short_id: "abcdef0".into(),
            parents: Vec::new(),
            author: "Ada".into(),
            time: 1_700_000_000,
            subject: "Subject".into(),
            refs: Vec::new(),
        };
        let now = 1_700_000_000 + 2 * 86_400;
        assert_eq!(text(CommitColumn::Author, &commit, now), "Ada");
        assert_eq!(text(CommitColumn::Date, &commit, now), "2 days ago");
        assert_eq!(text(CommitColumn::Id, &commit, now), "abcdef0");
        assert!(!right_aligned(CommitColumn::Author));
        assert!(right_aligned(CommitColumn::Id));
    }
}
