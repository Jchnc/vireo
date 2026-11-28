//! The bookmarks of a frame: a small bookmark in the strip of the gutter between
//! the numbers and the text, where the marks of changed lines are too. It
//! shares no room with breakpoints or run buttons, which have the left edge,
//! nor with the lightbulb, which takes the strip on the line of the cursor.

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{
    AnyElement, App, Bounds, Context, Hsla, Pixels, SharedString, TransformationMatrix, Window,
    point, px, size,
};
use vireo_ui::tip::Tip;
use vireo_ui::zoom::zoomed;
use vireo_ui::{ActiveVireoTheme as _, color};

use super::{Grid, tip_over};
use crate::geometry::gutter_padding_right;
use crate::rows::Visible;
use crate::view::EditorView;

/// Side of the icon. A bookmark fills about half of its width, so the box is
/// wider than what is seen.
const ICON: f32 = 12.0;
/// Where the box of the icon starts in the strip, past the bar of a changed
/// line, which is drawn at its left edge.
const LEFT: f32 = 5.0;
/// Where a click lands: the box of the icon, less what the bar takes.
const HIT_LEFT: f32 = 6.0;

/// The bookmarks of the lines in view.
#[derive(Default)]
pub(super) struct BookmarkMarks {
    icons: Vec<(Bounds<Pixels>, SharedString)>,
    color: Hsla,
    /// Where a click takes a bookmark away, with its line.
    pub hits: Vec<(Bounds<Pixels>, usize)>,
    /// What each says when the pointer rests on it.
    tips: Vec<(Bounds<Pixels>, Tip)>,
    tip_elements: Vec<AnyElement>,
}

impl BookmarkMarks {
    /// Lays out the tips of the bookmarks.
    pub(super) fn prepaint_tips(&mut self, window: &mut Window, cx: &mut App) {
        self.tip_elements = self
            .tips
            .iter()
            .enumerate()
            .map(|(index, (area, tip))| {
                tip_over("bookmark", index, (*area, tip.clone()), window, cx)
            })
            .collect();
    }

    pub(super) fn paint_tips(&mut self, window: &mut Window, cx: &mut App) {
        for tip in &mut self.tip_elements {
            tip.paint(window, cx);
        }
    }

    pub(super) fn paint(&self, window: &mut Window, cx: &App) {
        for (bounds, path) in &self.icons {
            if let Err(error) = window.paint_svg(
                *bounds,
                path.clone(),
                None,
                TransformationMatrix::unit(),
                self.color,
                cx,
            ) {
                tracing::warn!(%error, "failed to paint a bookmark");
            }
        }
    }
}

impl EditorView {
    /// The bookmarks of the lines in view, in the strip right of the numbers, but for the line of
    /// the lightbulb `bulb`.
    pub(super) fn bookmark_marks(
        &mut self,
        rows: &Visible,
        grid: &Grid,
        bulb: Option<usize>,
        cx: &Context<Self>,
    ) -> BookmarkMarks {
        let mut out = BookmarkMarks::default();
        self.bookmarks.hits.clear();
        if self.path().is_none() || !self.has_bookmarks() {
            return out;
        }
        out.color = Hsla::from(color(cx.vireo_theme().colors.accent));
        let strip = grid.bounds.left() + px(grid.gutter - gutter_padding_right());
        for mark in self.current_bookmarks() {
            if !rows.contains(mark.line) || bulb == Some(mark.line) {
                continue;
            }
            let top = grid.row_top(mark.line);
            let line_height = px(grid.line_height);
            let hit = Bounds::new(
                point(strip + zoomed(HIT_LEFT), top),
                size(px(gutter_padding_right()) - zoomed(HIT_LEFT), line_height),
            );
            let slot = Bounds::new(
                point(strip + zoomed(LEFT), top),
                size(zoomed(ICON), line_height),
            );
            out.icons.push((
                Bounds::centered_at(slot.center(), size(zoomed(ICON), zoomed(ICON))),
                IconName::Bookmark.path(),
            ));
            let tip = Tip::new(mark.label.as_deref().unwrap_or("Bookmark"));
            let tip = if mark.label.is_some() {
                tip.detail("Bookmark")
            } else {
                tip
            };
            out.tips.push((hit, tip));
            out.hits.push((hit, mark.line));
            self.bookmarks.hits.push((hit, mark.line));
        }
        out
    }
}
