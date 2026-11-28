//! The indent guides of a tree: thin vertical lines, one for each level a row
//! is set in, that show which rows belong to which folder.

use std::ops::Range;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    App, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};

use crate::form::FieldSize;
use crate::zoom::factor;

/// Name of the group a tree stands in, so that its guides show up while the
/// pointer is over it. The element that holds the rows calls
/// [`group`](gpui_kit::InteractiveElement::group) with it.
pub const TREE_GROUP: &str = "vireo-tree";

/// How strongly a guide shows at rest, as a share of the text color.
const REST: f32 = 0.12;

/// How strongly the guides show while the pointer is over the tree.
const HOVER: f32 = 0.2;

/// How strongly the guide of the folder around the selected row shows.
const SCOPE: f32 = 0.34;

/// The guides of one row: a line for each of the `levels` folders it is in.
///
/// A line stands under the chevron of its folder, so the levels of a tree
/// whose rows are set in `spacing` per level line up with the chevrons they
/// belong to, and the lines of the rows of a tree join into one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guides {
    levels: usize,
    spacing: f32,
    strong: Option<usize>,
}

impl Guides {
    /// The guides of a row `levels` deep in a tree that sets each level in
    /// by `spacing`.
    #[must_use]
    pub fn new(levels: usize, spacing: f32) -> Self {
        Self {
            levels,
            spacing,
            strong: None,
        }
    }

    /// Draws the guide of `level`, if any, stronger: that of the folder
    /// around the selected row, see [`Scope`].
    #[must_use]
    pub fn strong(mut self, level: Option<usize>) -> Self {
        self.strong = level;
        self
    }

    /// `content`, which stands among the rows of a tree without being one, such as a note under a
    /// row, with the lines run through it as through a row of `size`, so that they join those
    /// of the rows around it.
    pub fn through(self, content: impl IntoElement, size: FieldSize, cx: &App) -> Div {
        div()
            .relative()
            .w_full()
            // The border of a row, which the lines are placed inside of.
            .border_1()
            .border_color(Hsla::transparent_black())
            .child(content)
            .children(self.lines(size.inset(), size.icon(), cx))
    }

    /// The lines, for a row whose content starts `start` in, and whose
    /// chevron is `chevron` wide, both at a zoom of one.
    pub(super) fn lines(self, start: f32, chevron: f32, cx: &App) -> Vec<impl IntoElement> {
        let ink = cx.theme().foreground;
        (0..self.levels)
            .map(|level| {
                #[expect(clippy::cast_precision_loss, reason = "tree depth is small")]
                let left = start + level as f32 * self.spacing;
                let (rest, hover) = if self.strong == Some(level) {
                    (SCOPE, SCOPE)
                } else {
                    (REST, HOVER)
                };
                div()
                    .id(("guide", level))
                    .absolute()
                    // Over the row's own 1 px border too, so that the lines
                    // of the rows above and below join this one.
                    .top(px(-1.0))
                    .bottom(px(-1.0))
                    .left(px(column(left, chevron, factor())))
                    .w(px(1.0))
                    .bg(shade(ink, rest))
                    .group_hover(TREE_GROUP, move |line| line.bg(shade(ink, hover)))
            })
            .collect()
    }
}

/// The pixel, in a row, that a guide takes to run down the middle of a chevron that is `side`
/// wide and starts `left` in, both at a zoom of one.
///
/// A chevron is drawn from the whole pixel its left edge falls in, so the middle is that pixel
/// and half the side on, which at a fractional zoom is not where the same sum of the scaled
/// sizes lands.
fn column(left: f32, side: f32, zoom: f32) -> f32 {
    ((left * zoom).floor() + side * zoom / 2.0).floor()
}

/// `ink` at `strength` of its own strength.
fn shade(ink: Hsla, strength: f32) -> Hsla {
    ink.opacity(strength)
}

/// The folder whose guide is drawn stronger: the one around the selected
/// row, which holds the rows `rows` of a flat tree and is guided by the line
/// of `level`.
///
/// It is the selected folder itself while it is open, as what it shows is
/// what it holds; any other row is in the folder that opened it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    level: usize,
    rows: Range<usize>,
}

impl Scope {
    /// The scope of the row `selected` of a tree of `len` rows, whose
    /// `depth` function gives the depth of a row. Only the rows before
    /// `limit` are found, which is as far as the rows on screen go, so that
    /// a huge folder costs no more than what shows of it.
    pub fn around(
        len: usize,
        selected: usize,
        limit: usize,
        depth: impl Fn(usize) -> usize,
    ) -> Option<Self> {
        if selected >= len {
            return None;
        }
        let at = depth(selected);
        let opened = selected + 1 < len && depth(selected + 1) > at;
        let (folder, level) = if opened {
            (selected, at)
        } else {
            let level = at.checked_sub(1)?;
            let folder = (0..selected).rev().find(|&row| depth(row) == level)?;
            (folder, level)
        };
        let end = (folder + 1..len.min(limit))
            .find(|&row| depth(row) <= level)
            .unwrap_or(len.min(limit));
        Some(Self {
            level,
            rows: folder + 1..end,
        })
    }

    /// The level of the guide to draw stronger in `row`, if it is in the scope.
    #[must_use]
    pub fn level_in(scope: Option<&Self>, row: usize) -> Option<usize> {
        scope
            .filter(|scope| scope.rows.contains(&row))
            .map(|scope| scope.level)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The depths of a tree: `a/` with `b/` (two files) and a file, then `c`.
    ///
    /// ```text
    /// 0  a/
    /// 1    b/
    /// 2      x
    /// 2      y
    /// 1    z
    /// 0  c
    /// ```
    const DEPTHS: [usize; 6] = [0, 1, 2, 2, 1, 0];

    fn scope(selected: usize, limit: usize) -> Option<Scope> {
        Scope::around(DEPTHS.len(), selected, limit, |row| DEPTHS[row])
    }

    #[test]
    fn a_file_is_in_the_folder_that_holds_it() {
        let scope = scope(2, 6).expect("in a folder");
        assert_eq!((scope.level, scope.rows), (1, 2..4));
        let scope = self::scope(4, 6).expect("in a folder");
        assert_eq!((scope.level, scope.rows), (0, 1..5));
    }

    #[test]
    fn an_open_folder_is_its_own_scope() {
        let scope = scope(0, 6).expect("open");
        assert_eq!((scope.level, scope.rows), (0, 1..5));
        let scope = self::scope(1, 6).expect("open");
        assert_eq!((scope.level, scope.rows), (1, 2..4));
    }

    #[test]
    fn a_row_at_the_top_that_holds_nothing_has_no_scope() {
        assert_eq!(scope(5, 6), None);
        assert_eq!(scope(9, 6), None);
    }

    #[test]
    fn the_scope_stops_at_the_rows_on_screen() {
        let scope = scope(0, 3).expect("open");
        assert_eq!(scope.rows, 1..3);
    }

    #[test]
    fn only_rows_in_the_scope_get_the_strong_guide() {
        let scope = scope(2, 6);
        assert_eq!(Scope::level_in(scope.as_ref(), 3), Some(1));
        assert_eq!(Scope::level_in(scope.as_ref(), 4), None);
        assert_eq!(Scope::level_in(None, 3), None);
    }

    #[test]
    fn a_guide_runs_down_the_middle_of_the_chevron_it_belongs_to() {
        // The chevrons of a small row, which is set in by 6, 14 wide, and by 12 per level.
        let columns = |zoom: f32| [0.0, 12.0].map(|level| column(6.0 + level, 14.0, zoom));
        assert_eq!(columns(1.0), [13.0, 25.0]);
        assert_eq!(columns(1.25), [15.0, 30.0]);
        assert_eq!(columns(1.5), [19.0, 37.0]);
    }

    #[test]
    fn a_row_has_a_line_for_each_level() {
        assert_eq!(Guides::new(3, 12.0).levels, 3);
        assert_eq!(Guides::new(2, 12.0).strong(Some(1)).strong, Some(1));
    }
}
