//! Moving the cursor with the keyboard.
//!
//! The rows of a view are of three kinds: those of the view's own list, which the list scrolls
//! through; those of lists inside containers (the columns of a board, the panes of a split),
//! which are drawn in their panes; and those of tables, which have lists of their own. The arrow
//! keys, Home and End, Enter and Space, Shift with the arrows, Ctrl+A and Shift+F10 mean the same
//! in each, and move within the list or table the cursor is in. Without a cursor the first row
//! of the view is where it starts.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use vireo_ui::gpui::{Bounds, Context, IntoElement, Pixels, Point, Styled as _, canvas, point};
use vireo_ui::zoom::zoomed;

use super::lines::{self, Branch, RowLine};
use super::view::ExtensionView;

/// How far in from the left of a row the context menu of the keyboard opens, at a zoom of one.
const MENU_INSET: f32 = 28.0;

/// Where the bounds of the rows that are drawn outside the view's own list are kept, by id.
pub(super) type RowBounds = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

/// Where a key moves the cursor to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Previous,
    Next,
    First,
    Last,
}

/// The kind of rows the cursor is on.
pub(super) enum Route {
    /// A row of the table with this id.
    Table(String),
    /// The row with this id, in a list inside a container.
    Nested(String),
    /// A row of the view's own list, or nothing yet.
    Lines,
}

/// The place in a list of `len` rows that `target` moves the cursor from `current` to; none when
/// there are no rows. Moving past either end stays on it.
pub(super) fn target_index(target: Target, current: Option<usize>, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match (target, current) {
        (Target::First, _) | (Target::Next, None) => 0,
        (Target::Last, _) | (Target::Previous, None) => last,
        (Target::Next, Some(at)) => (at + 1).min(last),
        (Target::Previous, Some(at)) => at.saturating_sub(1),
    })
}

impl ExtensionView {
    /// Which rows the cursor is on.
    pub(super) fn route(&self) -> Route {
        if let Some(table) = &self.table_focus {
            return Route::Table(table.clone());
        }
        match &self.selected {
            Some(id) if self.nested.contains(id) => Route::Nested(id.clone()),
            _ => Route::Lines,
        }
    }

    /// Moves the cursor to `target` in the list or table it is in.
    pub(super) fn navigate(&mut self, target: Target, cx: &mut Context<Self>) {
        match self.route() {
            Route::Table(id) => self.table_step(&id, target, false, cx),
            Route::Nested(id) => {
                let rows = self.siblings(&id);
                let at = rows.iter().position(|row| row.row.id == id);
                if let Some(to) = target_index(target, at, rows.len()) {
                    let next = rows[to].row.id.clone();
                    self.select(&next, cx);
                }
            }
            Route::Lines => {
                let from = self.selected_line();
                let at = match target {
                    Target::First => lines::step_row(&self.lines, None, 1),
                    Target::Last => lines::step_row(&self.lines, None, -1),
                    Target::Next => lines::step_row(&self.lines, from, 1),
                    Target::Previous => lines::step_row(&self.lines, from, -1),
                };
                if at.is_none() && from.is_none() {
                    self.first_cursor(cx);
                } else {
                    self.select_at(at, cx);
                }
            }
        }
    }

    /// Puts the cursor on the first thing a view that has no rows of its own list has: the
    /// first table, or the first row of a list in a container.
    fn first_cursor(&mut self, cx: &mut Context<Self>) {
        let first_row = self.nested.iter().next().map(|row| row.row.id.clone());
        if let Some(table) = self.table_order.first().cloned() {
            self.table_step(&table, Target::First, false, cx);
        } else if let Some(row) = first_row {
            self.select(&row, cx);
        }
    }

    /// The rows of the list the nested row `id` is in, in the order they are drawn.
    pub(super) fn siblings(&self, id: &str) -> Vec<RowLine> {
        let Some(list) = self.nested.get(id).map(|row| row.list.id.clone()) else {
            return Vec::new();
        };
        self.nested
            .iter()
            .filter(|row| row.list.id == list)
            .cloned()
            .collect()
    }

    /// The ids of the rows from `from` to `to`, both included, in either order, among the rows
    /// of the list `to` is in.
    pub(super) fn siblings_between(&self, from: &str, to: &str) -> Vec<String> {
        let rows = self.siblings(to);
        let at = |id: &str| rows.iter().position(|row| row.row.id == id);
        let (Some(from), Some(to)) = (at(from), at(to)) else {
            return Vec::new();
        };
        rows[from.min(to)..=from.max(to)]
            .iter()
            .map(|row| row.row.id.clone())
            .collect()
    }

    /// Opens the branch the cursor is on; an open one steps into its first child.
    pub(super) fn nested_expand(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(line) = self.nested.get(id).cloned() else {
            return;
        };
        match line.branch {
            Branch::Closed => self.toggle_row(id, cx),
            Branch::Open => {
                let rows = self.siblings(id);
                let child = rows
                    .iter()
                    .position(|row| row.row.id == id)
                    .and_then(|at| rows.get(at + 1))
                    .filter(|next| next.depth > line.depth)
                    .map(|child| child.row.id.clone());
                if let Some(child) = child {
                    self.select(&child, cx);
                }
            }
            Branch::Loading | Branch::Leaf => {}
        }
    }

    /// Closes the branch the cursor is on; anything else steps out to the row it is in.
    pub(super) fn nested_collapse(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(line) = self.nested.get(id).cloned() else {
            return;
        };
        if matches!(line.branch, Branch::Open | Branch::Loading) {
            self.toggle_row(id, cx);
            return;
        }
        let rows = self.siblings(id);
        let parent = line.depth.checked_sub(1).and_then(|depth| {
            let at = rows.iter().position(|row| row.row.id == id)?;
            rows[..at]
                .iter()
                .rev()
                .find(|row| row.depth == depth)
                .map(|row| row.row.id.clone())
        });
        if let Some(parent) = parent {
            self.select(&parent, cx);
        }
    }

    /// Extends the selection of the list the cursor is in by `by` rows.
    pub(super) fn nested_extend(&mut self, id: &str, by: isize, cx: &mut Context<Self>) {
        let rows = self.siblings(id);
        let Some(at) = rows.iter().position(|row| row.row.id == id) else {
            return;
        };
        if let Some(next) = rows
            .get(at.saturating_add_signed(by))
            .filter(|next| next.list.multiple)
        {
            let next = next.row.id.clone();
            self.extend_to(&next, cx);
        }
    }

    /// A recorder of where the row `id` is drawn, for the menu that the keyboard opens under it.
    pub(super) fn bounds_recorder(&self, id: &str) -> impl IntoElement + use<> {
        let (bounds, id) = (Rc::clone(&self.row_bounds), id.to_owned());
        canvas(
            move |frame, _, _| {
                bounds.borrow_mut().insert(id.clone(), frame);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }

    /// Where the context menu of the cursor opens, when it is in a list inside a container or
    /// in a table; nothing when the cursor has no menu or has not been drawn.
    pub(super) fn outside_menu_anchor(&mut self) -> Option<Point<Pixels>> {
        match self.route() {
            Route::Table(id) => self.table_menu_anchor(&id),
            Route::Nested(id) => {
                if self.nested.get(&id)?.row.menu.is_empty() {
                    return None;
                }
                let bounds = *self.row_bounds.borrow().get(&id)?;
                self.menu_row = Some(id);
                Some(point(bounds.left() + zoomed(MENU_INSET), bounds.bottom()))
            }
            Route::Lines => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_moves_one_row_and_stays_at_either_end() {
        assert_eq!(target_index(Target::Next, Some(1), 4), Some(2));
        assert_eq!(target_index(Target::Next, Some(3), 4), Some(3));
        assert_eq!(target_index(Target::Previous, Some(1), 4), Some(0));
        assert_eq!(target_index(Target::Previous, Some(0), 4), Some(0));
        assert_eq!(target_index(Target::First, Some(2), 4), Some(0));
        assert_eq!(target_index(Target::Last, Some(0), 4), Some(3));
    }

    #[test]
    fn without_a_cursor_the_keys_start_at_the_first_or_last_row_and_empty_lists_have_none() {
        assert_eq!(target_index(Target::Next, None, 4), Some(0));
        assert_eq!(target_index(Target::Previous, None, 4), Some(3));
        assert_eq!(target_index(Target::Next, None, 0), None);
        assert_eq!(target_index(Target::Last, Some(0), 0), None);
    }
}
