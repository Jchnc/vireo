//! What is selected in the lists of a view, and what the keys, the pointer and a drag do with it.
//!
//! A row is selected by being the cursor, which the arrow keys move and a plain click sets. A
//! list that says it takes several lets Ctrl add a row to what is selected or take it out, Shift
//! select everything from where the selection started, and Ctrl+A select the whole list. The
//! functions of a row hear its key and the key of every row selected with it, so one function
//! can act on all of them.

use std::collections::HashSet;

use vireo_extensions::{HandlerId, ViewValue};
use vireo_ui::gpui::{Context, Modifiers, Pixels, Point, SharedString, Window, point};
use vireo_ui::zoom::zoomed;

use super::id::ViewId;
use super::lines::{self, Branch, RowLine};
use super::view::ExtensionView;
use super::{ExtendNext, ExtendPrevious, SelectAll};

/// How far in from the left of a row the context menu of the keyboard opens, at a zoom of one.
const MENU_INSET: f32 = 28.0;

/// Rows being dragged to another place of their list.
#[derive(Debug, Clone)]
pub(super) struct DraggedRows {
    pub view: ViewId,
    /// The list the rows are in, which is the only one they can be dropped in.
    pub list: String,
    /// The keys of the rows, in the order of the list.
    pub keys: Vec<String>,
    /// What the chip that follows the pointer says.
    pub label: SharedString,
    /// The line the row that was picked up is on.
    pub from: usize,
}

impl ExtensionView {
    /// The key of the row `id`, and the keys of the rows selected with it, which are only its
    /// own unless the row is one of several that are.
    pub(super) fn keys_of(&self, id: &str) -> Option<(String, Vec<String>)> {
        let line = lines::row_at(&self.lines, lines::find_row(&self.lines, id)?)?;
        let key = line.row.key.clone();
        if !(line.list.multiple && self.chosen.contains(id)) {
            return Some((key.clone(), vec![key]));
        }
        let keys = self
            .lines
            .iter()
            .filter_map(|other| match other {
                lines::Line::Row(row)
                    if row.list.id == line.list.id && self.chosen.contains(&row.row.id) =>
                {
                    Some(row.row.key.clone())
                }
                _ => None,
            })
            .collect();
        Some((key, keys))
    }

    /// Runs the function `handler` names for the row `id`, with its key and those selected with
    /// it.
    pub(super) fn run_row(&mut self, handler: &HandlerId, id: &str, cx: &mut Context<Self>) {
        if let Some((key, keys)) = self.keys_of(id) {
            self.run(handler, ViewValue::Keys { key, keys }, cx);
        }
    }

    /// Makes the row `id` the cursor, and `chosen` what is selected; its list hears of it when
    /// either moved.
    fn set_selection(&mut self, id: &str, chosen: HashSet<String>, cx: &mut Context<Self>) {
        let moved = self.selected.as_deref() != Some(id) || self.chosen != chosen;
        self.selected = Some(id.to_owned());
        self.chosen = chosen;
        if !moved {
            return;
        }
        self.refresh_scope(cx);
        if let Some(at) = lines::find_row(&self.lines, id) {
            self.list.scroll_to_reveal_item(at);
            if let Some(handler) =
                lines::row_at(&self.lines, at).and_then(|row| row.list.select.clone())
            {
                self.run_row(&handler, id, cx);
            }
        }
        cx.notify();
    }

    /// Selects the row `id` and no other, and tells the list's function.
    pub(super) fn select(&mut self, id: &str, cx: &mut Context<Self>) {
        self.anchor = Some(id.to_owned());
        self.set_selection(id, HashSet::from([id.to_owned()]), cx);
    }

    /// Adds the row `id` to what is selected, or takes it out when it is.
    fn toggle_chosen(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut chosen = self.chosen.clone();
        if !chosen.remove(id) {
            chosen.insert(id.to_owned());
        }
        self.anchor = Some(id.to_owned());
        self.set_selection(id, chosen, cx);
    }

    /// Selects the rows from where the selection started to the row `id`.
    fn extend_to(&mut self, id: &str, cx: &mut Context<Self>) {
        let from = self
            .anchor
            .as_deref()
            .or(self.selected.as_deref())
            .and_then(|anchor| lines::find_row(&self.lines, anchor));
        let (Some(from), Some(to)) = (from, lines::find_row(&self.lines, id)) else {
            return;
        };
        let chosen = lines::rows_between(&self.lines, from, to)
            .into_iter()
            .collect();
        self.set_selection(id, chosen, cx);
    }

    /// Whether the row `id` is in a list that takes several rows.
    fn takes_several(&self, id: &str) -> bool {
        lines::find_row(&self.lines, id)
            .and_then(|at| lines::row_at(&self.lines, at))
            .is_some_and(|row| row.list.multiple)
    }

    /// Moves the end of the selection by `by` rows.
    fn extend_by(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone().filter(|id| self.takes_several(id)) else {
            return;
        };
        let at = lines::step_row(&self.lines, lines::find_row(&self.lines, &id), by);
        if let Some(next) = at
            .and_then(|at| lines::row_at(&self.lines, at))
            .filter(|next| next.list.multiple)
            .map(|next| next.row.id.clone())
        {
            self.extend_to(&next, cx);
        }
    }

    pub(super) fn extend_previous(
        &mut self,
        _: &ExtendPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.extend_by(-1, cx);
    }

    pub(super) fn extend_next(&mut self, _: &ExtendNext, _: &mut Window, cx: &mut Context<Self>) {
        self.extend_by(1, cx);
    }

    /// Selects every row of the list the cursor is in, when it takes several.
    pub(super) fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone().filter(|id| self.takes_several(id)) else {
            return;
        };
        if let Some(at) = lines::find_row(&self.lines, &id) {
            let chosen = lines::rows_of_list(&self.lines, at).into_iter().collect();
            self.set_selection(&id, chosen, cx);
        }
    }

    /// What a click on the row `id` does. With Ctrl or Shift, in a list that takes several rows,
    /// it only changes what is selected. Otherwise the row is selected alone, a branch opens or
    /// closes, and the row's own function runs.
    pub(super) fn click_row(
        &mut self,
        id: &str,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some(line) = self.line_of(id) else {
            return;
        };
        if line.list.multiple && modifiers.control {
            self.toggle_chosen(id, cx);
            return;
        }
        if line.list.multiple && modifiers.shift {
            self.extend_to(id, cx);
            return;
        }
        self.select(id, cx);
        self.open_and_run(&line, cx);
    }

    /// What Enter does on the cursor: what a click on it does, though the rows selected with it
    /// stay selected for its function to hear.
    pub(super) fn activate_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(line) = self.line_of(&id) else {
            return;
        };
        if !(line.list.multiple && self.chosen.len() > 1) {
            self.select(&id, cx);
        }
        self.open_and_run(&line, cx);
    }

    fn open_and_run(&mut self, line: &RowLine, cx: &mut Context<Self>) {
        if line.branch != Branch::Leaf {
            self.toggle_row(&line.row.id, cx);
        }
        if let Some(handler) = &line.row.on_click {
            self.run_row(handler, &line.row.id, cx);
        }
    }

    fn line_of(&self, id: &str) -> Option<RowLine> {
        lines::row_at(&self.lines, lines::find_row(&self.lines, id)?).cloned()
    }

    /// A press of the right button on the row `id`: the row the context menu is about. A row
    /// that is not one of those selected becomes the only one, as it does in any list.
    pub(super) fn press_row_menu(&mut self, id: &str, cx: &mut Context<Self>) {
        self.menu_row = Some(id.to_owned());
        if !(self.takes_several(id) && self.chosen.contains(id)) {
            self.select(id, cx);
        }
    }

    /// Where the context menu of the cursor opens when the keyboard asks for it, and notes that
    /// the menu is about the cursor; nothing when the cursor has no menu.
    pub(super) fn menu_anchor(&mut self) -> Option<Point<Pixels>> {
        let id = self.selected.clone()?;
        let at = lines::find_row(&self.lines, &id)?;
        if lines::row_at(&self.lines, at)?.row.menu.is_empty() {
            return None;
        }
        let bounds = self.list.bounds_for_item(at)?;
        self.menu_row = Some(id);
        Some(point(bounds.left() + zoomed(MENU_INSET), bounds.bottom()))
    }

    /// The rows a drag picked up by the row `id` carries.
    pub(super) fn dragged_by(&self, id: &str) -> Option<DraggedRows> {
        let at = lines::find_row(&self.lines, id)?;
        let line = lines::row_at(&self.lines, at)?;
        let (_, keys) = self.keys_of(id)?;
        let label = match keys.len() {
            1 => SharedString::from(line.row.label.clone()),
            count => format!("{count} items").into(),
        };
        Some(DraggedRows {
            view: self.id,
            list: line.list.id.clone(),
            keys,
            label,
            from: at,
        })
    }

    /// Rows were dropped on the row `target`: the list's function hears where they go, after the
    /// row when they came from above it and before it when they came from below.
    pub(super) fn drop_rows(&mut self, rows: &DraggedRows, target: &str, cx: &mut Context<Self>) {
        let Some(at) = lines::find_row(&self.lines, target) else {
            return;
        };
        let Some(line) = lines::row_at(&self.lines, at).cloned() else {
            return;
        };
        let Some(handler) = line.list.on_move.clone() else {
            return;
        };
        if rows.view != self.id || rows.list != line.list.id || rows.keys.contains(&line.row.key) {
            return;
        }
        self.run(
            &handler,
            ViewValue::Move {
                keys: rows.keys.clone(),
                target: line.row.key.clone(),
                after: rows.from < at,
            },
            cx,
        );
    }
}
