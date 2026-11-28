//! The indent guides of the trees of the panels: how far a level is set in, and the guides and
//! the scope of the selected row that follow the `workbench.tree_lines` setting.
//!
//! The drawing is the shared [`Guides`] of the list rows; this is what every tree around it
//! decides the same way, so that the explorer, the changes, the search results, the problems and
//! the debugger agree on the step, on when the lines show and on which of them stands out.

use vireo_ui::gpui::App;
use vireo_ui::list::{Guides, Scope};

use crate::settings;

/// How far each level of a tree is set in, which lines the chevrons of a level up with the guide
/// of the level before it.
pub(crate) const INDENT: f32 = 12.0;

/// How far a row `depth` levels deep is set in.
pub(crate) fn indent(depth: usize) -> f32 {
    #[expect(clippy::cast_precision_loss, reason = "a tree is a few levels deep")]
    let depth = depth as f32;
    depth * INDENT
}

/// The folder around the row `selected` of a tree of `len` rows, whose `depth` function gives the
/// depth of a row, as far as the rows before `limit`: the one whose guide shows stronger. There
/// is none when the trees go without guides.
pub(crate) fn scope(
    len: usize,
    selected: Option<usize>,
    limit: usize,
    depth: impl Fn(usize) -> usize,
    cx: &App,
) -> Option<Scope> {
    if !settings::tree_lines(cx) {
        return None;
    }
    Scope::around(len, selected?, limit, depth)
}

/// The guides of the row at `index`, which is `depth` levels deep, in the `scope` of the selected
/// row; none when the trees go without guides.
pub(crate) fn guides(
    index: usize,
    depth: usize,
    scope: Option<&Scope>,
    cx: &App,
) -> Option<Guides> {
    settings::tree_lines(cx)
        .then(|| Guides::new(depth, INDENT).strong(Scope::level_in(scope, index)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_is_set_in_by_one_step() {
        assert!((indent(0) - 0.0).abs() < f32::EPSILON);
        assert!((indent(3) - 3.0 * INDENT).abs() < f32::EPSILON);
    }
}
