//! A table of a view: its columns, the order its rows are in and which are selected.
//!
//! The rows are drawn by a list of their own, so a table of ten thousand rows costs what the
//! rows in sight cost. Sorting is done here, from the words or numbers of the cells, without
//! asking the script, and costs one pass over the rows each time the tree or the sort changes.

use std::cmp::Ordering;
use std::collections::HashSet;

use vireo_extensions::{Align, Cell, Column, Height, Sort, Table, TableRow, ViewValue};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ListAlignment, ListState, Modifiers, MouseButton, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled, Window, div, list, point, px,
};
use vireo_ui::list::ListRow;
use vireo_ui::menu::{Menu, MenuItem};
use vireo_ui::scrolled;
use vireo_ui::sidebar::EmptyState;
use vireo_ui::zoom::{crisp, zoomed};

use super::draw::{cell_pill, tone_color};
use super::nav::{Target, target_index};
use super::view::ExtensionView;

/// How tall a row of a table is, at a zoom of one.
const ROW_HEIGHT: f32 = 24.0;

/// How tall the heading of a table is.
const HEADER_HEIGHT: f32 = 26.0;

/// How many rows a table shows before it scrolls, when it is as tall as its rows.
const FIT_ROWS: usize = 14;

/// The narrowest a column without a width is.
const MIN_COLUMN: f32 = 72.0;

/// How much room at the end of a row the scrollbar has, which is over the list when it shows,
/// at a zoom of one.
const GUTTER: f32 = 16.0;

/// How far past the visible rows the list measures.
const OVERDRAW: f32 = 240.0;

/// How far in from the left of a row the context menu of the keyboard opens, at a zoom of one.
const MENU_INSET: f32 = 28.0;

/// How the row that is chosen joins what is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Selecting {
    /// It is all that is selected.
    Alone,
    /// It is added, or taken out when it is selected.
    Toggle,
    /// Everything from where the selection started to it is selected.
    Extend,
}

/// What a table remembers between two trees of its view.
pub(super) struct TableState {
    list: ListState,
    /// The table as the last tree described it.
    table: Table,
    /// The tree it is from, to tell when the rows have to be put in order again.
    generation: u64,
    sort: Option<Sort>,
    /// The rows as they are shown: positions in `table.rows`.
    order: Vec<usize>,
    /// The row the cursor is on, by key, and those that are selected.
    cursor: Option<String>,
    chosen: HashSet<String>,
    anchor: Option<String>,
    /// The width of the list when every row was last given the height of a row.
    hinted_width: Pixels,
}

impl TableState {
    fn new(table: &Table, generation: u64) -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            table: table.clone(),
            generation: generation.wrapping_sub(1),
            sort: None,
            order: Vec::new(),
            cursor: table.selected.clone(),
            chosen: table.selected.iter().cloned().collect(),
            anchor: None,
            hinted_width: Pixels::ZERO,
        }
    }

    /// The rows in the order of `sort`: the order the script gave them without one.
    fn arrange(&mut self, sort: Option<&Sort>) {
        let rows = &self.table.rows;
        self.order = (0..rows.len()).collect();
        let Some(sort) = sort else {
            return;
        };
        let Some(column) = self
            .table
            .columns
            .iter()
            .position(|column| column.key == sort.column)
        else {
            return;
        };
        self.order.sort_by(|&a, &b| {
            let order = compare(&rows[a].cells[column], &rows[b].cells[column]);
            if sort.descending {
                order.reverse()
            } else {
                order
            }
        });
    }

    /// The keys of the rows between the keys `from` and `to`, in the order they are shown.
    fn between(&self, from: &str, to: &str) -> HashSet<String> {
        let at = |key: &str| {
            self.order
                .iter()
                .position(|&row| self.table.rows[row].key == key)
        };
        let (Some(from), Some(to)) = (at(from), at(to)) else {
            return HashSet::new();
        };
        self.order[from.min(to)..=from.max(to)]
            .iter()
            .map(|&row| self.table.rows[row].key.clone())
            .collect()
    }

    fn row_at(&self, at: usize) -> Option<&TableRow> {
        self.order.get(at).map(|&row| &*self.table.rows[row])
    }
}

/// Numbers by their value, the rest by their words without regard to case.
fn compare(a: &Cell, b: &Cell) -> Ordering {
    match (a.number, b.number) {
        (Some(a), Some(b)) => a.get().total_cmp(&b.get()),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.text.to_lowercase().cmp(&b.text.to_lowercase()),
    }
}

impl ExtensionView {
    /// The state of the table, put in order if the tree or the sort is not what it was sorted for.
    fn table_state(&mut self, table: &Table) -> &mut TableState {
        let generation = self.generation;
        let sort = self
            .memory
            .sorts
            .get(&table.id)
            .cloned()
            .or_else(|| table.sort.clone());
        let state = self
            .tables
            .entry(table.id.clone())
            .or_insert_with(|| TableState::new(table, generation));
        if state.generation != generation || state.sort != sort {
            if state.generation != generation {
                state.table = table.clone();
                let present: HashSet<&str> =
                    table.rows.iter().map(|row| row.key.as_str()).collect();
                state.chosen.retain(|key| present.contains(key.as_str()));
            }
            state.generation = generation;
            state.arrange(sort.as_ref());
            state.sort = sort;
            let count = state.order.len();
            state.list.reset(count);
            state.hinted_width = Pixels::ZERO;
        }
        state
    }

    /// The table drawn: its heading, and a list of its rows.
    pub(super) fn table_block(&mut self, table: &Table, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let state = self.table_state(table);
        // The scrollbar is sized by what the list knows of its rows, so until they are measured
        // each is as tall as a row; the list forgets that when its width changes.
        let width = state.list.viewport_bounds().size.width;
        if width > Pixels::ZERO && width != state.hinted_width {
            state
                .list
                .clone()
                .with_uniform_item_height(crisp(ROW_HEIGHT));
            state.hinted_width = width;
        }
        let (list_state, count) = (state.list.clone(), state.order.len());
        let sort = state.sort.clone();
        let heading = h_flex()
            .h(crisp(HEADER_HEIGHT))
            .flex_none()
            .pl(zoomed(8.0))
            .pr(zoomed(GUTTER))
            .gap(zoomed(8.0))
            .border_b_1()
            .border_color(theme.border)
            .text_size(zoomed(11.5))
            .text_color(theme.muted_foreground)
            .font_weight(FontWeight::MEDIUM)
            .children(table.columns.iter().map(|column| {
                let sorted = sort
                    .as_ref()
                    .filter(|sort| sort.column == column.key)
                    .map(|sort| sort.descending);
                Self::column_heading(&table.id, column, sorted, cx)
            }));
        let id = table.id.clone();
        let this = cx.entity();
        let body: AnyElement = if count == 0 {
            EmptyState::new(
                IconName::Table,
                table.empty.clone().unwrap_or_else(|| "No rows".to_owned()),
            )
            .into_any_element()
        } else {
            let rows = list(list_state.clone(), move |at, window, cx| {
                this.update(cx, |view, cx| view.table_row(&id, at, window, cx))
            })
            .size_full();
            scrolled(rows, &list_state).into_any_element()
        };
        let height = match table.height {
            Height::Fit => Some(
                crisp(HEADER_HEIGHT)
                    + crisp(ROW_HEIGHT)
                        * f32::from(u8::try_from(count.clamp(1, FIT_ROWS)).unwrap_or(1)),
            ),
            Height::Pixels(pixels) => Some(zoomed(f32::from(pixels))),
            Height::Fill => None,
        };
        v_flex()
            .w_full()
            .min_w_0()
            .when_some(height, Styled::h)
            .when(height.is_none(), |el| el.flex_1().min_h_0().h_full())
            .child(heading)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn column_heading(
        table: &str,
        column: &Column,
        sorted: Option<bool>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let title: SharedString = column.title.clone().into();
        let cell = cell_box(column.width, column.align)
            .id(SharedString::from(format!(
                "ext-col-{table}-{}",
                column.key
            )))
            .gap(zoomed(3.0))
            .child(title)
            .when_some(sorted, |el, descending| {
                el.child(vireo_ui::gpui::component::Icon::new(if descending {
                    IconName::ArrowDown
                } else {
                    IconName::ArrowUp
                }))
            });
        if !column.sortable {
            return cell.into_any_element();
        }
        let (table, key) = (table.to_owned(), column.key.clone());
        cell.cursor_pointer()
            .hover(move |style| style.text_color(theme.foreground))
            .on_click(cx.listener(move |this, _, _, cx| this.sort_table(&table, &key, cx)))
            .into_any_element()
    }

    /// The person chose a column heading: ascending, then descending, then as the script has it.
    fn sort_table(&mut self, table: &str, column: &str, cx: &mut Context<Self>) {
        let Some(state) = self.tables.get(table) else {
            return;
        };
        let next = match &state.sort {
            Some(sort) if sort.column == column && !sort.descending => Some(Sort {
                column: column.to_owned(),
                descending: true,
            }),
            Some(sort) if sort.column == column => None,
            _ => Some(Sort {
                column: column.to_owned(),
                descending: false,
            }),
        };
        let on_sort = state.table.on_sort.clone();
        match &next {
            Some(sort) => {
                self.memory.sorts.insert(table.to_owned(), sort.clone());
            }
            None => {
                // An entry that says "unsorted" outlives the script's own sort.
                self.memory.sorts.insert(
                    table.to_owned(),
                    Sort {
                        column: String::new(),
                        descending: false,
                    },
                );
            }
        }
        if let Some(handler) = on_sort {
            let value = next.map_or_else(
                || ViewValue::Text(String::new()),
                |sort| ViewValue::Text(format!("{}\u{1f}{}", sort.column, sort.descending)),
            );
            self.run(&handler, value, cx);
        }
        cx.notify();
    }

    /// The row at `at` of the table `id`, in the order it is shown.
    fn table_row(
        &mut self,
        id: &str,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.tables.get(id) else {
            return div().into_any_element();
        };
        let Some(row) = state.row_at(at).cloned() else {
            return div().into_any_element();
        };
        let columns = state.table.columns.clone();
        let chosen = state.chosen.contains(&row.key) || state.cursor.as_deref() == Some(&row.key);
        let focused =
            vireo_ui::gpui::Focusable::focus_handle(self, cx).contains_focused(window, cx);
        let theme = cx.theme().clone();
        let tone = tone_color(row.tone, cx);
        let cells = h_flex()
            .w_full()
            .min_w_0()
            .pr(zoomed(GUTTER - 8.0))
            .gap(zoomed(8.0))
            .when_some(tone, Styled::text_color)
            .children(columns.iter().zip(&row.cells).map(|(column, cell)| {
                cell_box(column.width, column.align)
                    .child(cell_content(cell, &theme, cx))
                    .into_any_element()
            }));
        let (table, key) = (id.to_owned(), row.key.clone());
        let (menu_table, menu_key) = (id.to_owned(), row.key.clone());
        ListRow::new(SharedString::from(format!("ext-trow-{id}-{}", row.key)))
            .w_full()
            .selected(chosen)
            .focused(focused)
            .label(cells)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_table_row(&table, &key, event.modifiers(), window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, _, cx| {
                    this.press_table_menu(&menu_table, &menu_key, cx);
                }),
            )
            .into_any_element()
    }

    /// What a click on a row does: select it, or with Ctrl and Shift add to the selection of a
    /// table that takes several rows; and tell the script.
    fn click_table_row(
        &mut self,
        id: &str,
        key: &str,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let multiple = self
            .tables
            .get(id)
            .is_some_and(|state| state.table.multiple);
        let how = if multiple && vireo_ui::primary_held(&modifiers) {
            Selecting::Toggle
        } else if multiple && modifiers.shift {
            Selecting::Extend
        } else {
            Selecting::Alone
        };
        self.select_table_key(id, key, how, cx);
        if how == Selecting::Alone {
            self.run_table_click(id, cx);
        }
    }

    /// Changes what is selected in the table `id` to include the row `key`, as `how` says, makes
    /// the row the cursor, takes the keys of the view's own rows out of the selection and tells
    /// the script.
    fn select_table_key(&mut self, id: &str, key: &str, how: Selecting, cx: &mut Context<Self>) {
        let Some(state) = self.tables.get_mut(id) else {
            return;
        };
        match how {
            Selecting::Toggle => {
                if !state.chosen.remove(key) {
                    state.chosen.insert(key.to_owned());
                }
                state.anchor = Some(key.to_owned());
            }
            Selecting::Extend => {
                let from = state.anchor.clone().or_else(|| state.cursor.clone());
                state.chosen = from.map_or_else(
                    || HashSet::from([key.to_owned()]),
                    |from| state.between(&from, key),
                );
            }
            Selecting::Alone => {
                state.chosen = HashSet::from([key.to_owned()]);
                state.anchor = Some(key.to_owned());
            }
        }
        state.cursor = Some(key.to_owned());
        if let Some(at) = state
            .order
            .iter()
            .position(|&row| state.table.rows[row].key == key)
        {
            state.list.scroll_to_reveal_item(at);
        }
        let on_select = state.table.on_select.clone();
        // The cursor is in the table, and no longer in a list of the view.
        self.table_focus = Some(id.to_owned());
        self.selected = None;
        self.chosen.clear();
        if let Some(handler) = on_select {
            let value = ViewValue::Keys {
                key: key.to_owned(),
                keys: self.table_keys(id),
            };
            self.run(&handler, value, cx);
        }
        cx.notify();
    }

    /// Tells the script that the row the cursor is on in the table `id` was used.
    fn run_table_click(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(state) = self.tables.get(id) else {
            return;
        };
        let (Some(handler), Some(key)) = (state.table.on_click.clone(), state.cursor.clone())
        else {
            return;
        };
        let value = ViewValue::Keys {
            key,
            keys: self.table_keys(id),
        };
        self.run(&handler, value, cx);
    }

    /// Moves the cursor of the table `id` to `target`, extending the selection when it is asked
    /// to and the table takes several rows.
    pub(super) fn table_step(
        &mut self,
        id: &str,
        target: Target,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.tables.get(id) else {
            return;
        };
        let at = state.cursor.as_ref().and_then(|key| {
            state
                .order
                .iter()
                .position(|&row| &state.table.rows[row].key == key)
        });
        let Some(to) = target_index(target, at, state.order.len()) else {
            return;
        };
        let key = state.table.rows[state.order[to]].key.clone();
        let how = if extend && state.table.multiple {
            Selecting::Extend
        } else {
            Selecting::Alone
        };
        self.select_table_key(id, &key, how, cx);
    }

    /// What Enter does on the cursor of the table `id`: what a click on its row does.
    pub(super) fn table_activate(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .tables
            .get(id)
            .is_some_and(|state| state.cursor.is_some())
        {
            self.run_table_click(id, cx);
        }
    }

    /// Selects every row of the table `id`, when it takes several.
    pub(super) fn table_select_all(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(state) = self.tables.get_mut(id).filter(|state| state.table.multiple) else {
            return;
        };
        state.chosen = state.table.rows.iter().map(|row| row.key.clone()).collect();
        cx.notify();
    }

    /// Where the context menu of the cursor of the table `id` opens when the keyboard asks for
    /// it, and notes that the menu is about it; nothing when the table has no menu or the row is
    /// not in sight.
    pub(super) fn table_menu_anchor(&mut self, id: &str) -> Option<Point<Pixels>> {
        let state = self.tables.get(id)?;
        if state.table.menu.is_empty() {
            return None;
        }
        let key = state.cursor.clone()?;
        let at = state
            .order
            .iter()
            .position(|&row| state.table.rows[row].key == key)?;
        let bounds = state.list.bounds_for_item(at)?;
        self.menu_table = Some((id.to_owned(), key));
        Some(point(bounds.left() + zoomed(MENU_INSET), bounds.bottom()))
    }

    /// The keys of the rows selected in the table `id`, in the order they are shown.
    fn table_keys(&self, id: &str) -> Vec<String> {
        let Some(state) = self.tables.get(id) else {
            return Vec::new();
        };
        state
            .order
            .iter()
            .map(|&row| &state.table.rows[row].key)
            .filter(|key| state.chosen.contains(*key))
            .cloned()
            .collect()
    }

    /// A press of the right button on a row of a table: the row the context menu is about.
    fn press_table_menu(&mut self, id: &str, key: &str, cx: &mut Context<Self>) {
        self.menu_table = Some((id.to_owned(), key.to_owned()));
        if self
            .tables
            .get(id)
            .is_some_and(|state| !state.chosen.contains(key))
            && let Some(state) = self.tables.get_mut(id)
        {
            state.chosen = HashSet::from([key.to_owned()]);
            state.cursor = Some(key.to_owned());
        }
        cx.notify();
    }

    /// The menu of the table row the pointer pressed, with each entry running its function with
    /// the key of the row and of those selected with it.
    pub(super) fn table_menu(&mut self, cx: &mut Context<Self>) -> Option<Menu> {
        let (id, key) = self.menu_table.take()?;
        let entries = self.tables.get(&id)?.table.menu.clone();
        let keys = self.table_keys(&id);
        let weak = cx.weak_entity();
        Some(entries.iter().fold(Menu::new(), |menu, entry| match entry {
            vireo_extensions::MenuEntry::Separator => menu.separator(),
            vireo_extensions::MenuEntry::Item {
                label,
                icon,
                danger,
                on_click,
            } => {
                let (handler, key, keys) = (on_click.clone(), key.clone(), keys.clone());
                let item = icon
                    .as_deref()
                    .and_then(vireo_ui::lucide)
                    .into_iter()
                    .fold(MenuItem::new(label.clone()), MenuItem::icon)
                    .disabled(handler.is_none())
                    .on_view(&weak, move |this, _, cx| {
                        if let Some(handler) = &handler {
                            let value = ViewValue::Keys {
                                key: key.clone(),
                                keys: keys.clone(),
                            };
                            this.run(handler, value, cx);
                        }
                    });
                menu.item(if *danger { item.danger() } else { item })
            }
        }))
    }
}

/// The box a cell or a heading of a column is drawn in.
fn cell_box(width: Option<u16>, align: Align) -> vireo_ui::gpui::Div {
    h_flex()
        .items_center()
        .overflow_hidden()
        .whitespace_nowrap()
        .map_width(width)
        .map(|cell| match align {
            Align::Start => cell.justify_start(),
            Align::Center => cell.justify_center(),
            Align::End => cell.justify_end(),
        })
}

trait ColumnWidth {
    fn map_width(self, width: Option<u16>) -> Self;
}

impl ColumnWidth for vireo_ui::gpui::Div {
    fn map_width(self, width: Option<u16>) -> Self {
        match width {
            Some(width) => self.w(zoomed(f32::from(width))).flex_none(),
            None => self.flex_1().min_w(zoomed(MIN_COLUMN)),
        }
    }
}

/// What a cell shows: an icon, then its words, in a pill when it asks for one.
fn cell_content(
    cell: &Cell,
    theme: &vireo_ui::gpui::component::Theme,
    cx: &Context<ExtensionView>,
) -> AnyElement {
    let color = tone_color(cell.tone, cx);
    if cell.badge {
        return cell_pill(&cell.text, cell.tone, cx);
    }
    h_flex()
        .gap(zoomed(5.0))
        .min_w_0()
        .items_center()
        .when_some(color, Styled::text_color)
        .when_some(
            cell.icon.as_deref().and_then(vireo_ui::lucide),
            |el, icon| {
                el.child(
                    vireo_ui::gpui::component::Icon::new(icon)
                        .size(zoomed(13.0))
                        .text_color(color.unwrap_or(theme.muted_foreground)),
                )
            },
        )
        .child(div().min_w_0().truncate().child(cell.text.clone()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use vireo_extensions::Num;

    use super::*;

    fn cell(text: &str, number: Option<f64>) -> Cell {
        Cell {
            text: text.to_owned(),
            number: number.and_then(Num::new),
            ..Cell::default()
        }
    }

    fn table(rows: &[(&str, Cell)]) -> Table {
        Table {
            id: "t".to_owned(),
            columns: vec![Column {
                key: "c".to_owned(),
                title: "C".to_owned(),
                width: None,
                align: Align::Start,
                sortable: true,
            }],
            rows: rows
                .iter()
                .map(|(key, cell)| {
                    std::sync::Arc::new(TableRow {
                        key: (*key).to_owned(),
                        cells: vec![cell.clone()],
                        tone: None,
                    })
                })
                .collect(),
            selected: None,
            multiple: false,
            sort: None,
            height: Height::Fit,
            empty: None,
            on_select: None,
            on_click: None,
            on_sort: None,
            menu: Vec::new(),
        }
    }

    fn keys(state: &TableState) -> Vec<&str> {
        state
            .order
            .iter()
            .map(|&row| state.table.rows[row].key.as_str())
            .collect()
    }

    #[test]
    fn numbers_sort_by_value_and_words_without_regard_to_case() {
        let rows = [
            ("nine", cell("9", Some(9.0))),
            ("ten", cell("10", Some(10.0))),
            ("two", cell("2", Some(2.0))),
        ];
        let mut state = TableState::new(&table(&rows), 1);
        let sort = |descending| Sort {
            column: "c".to_owned(),
            descending,
        };
        state.arrange(Some(&sort(false)));
        assert_eq!(keys(&state), ["two", "nine", "ten"]);
        state.arrange(Some(&sort(true)));
        assert_eq!(keys(&state), ["ten", "nine", "two"]);
        state.arrange(None);
        assert_eq!(keys(&state), ["nine", "ten", "two"]);

        let words = [
            ("b", cell("banana", None)),
            ("a", cell("Apple", None)),
            ("c", cell("cherry", None)),
        ];
        let mut state = TableState::new(&table(&words), 1);
        state.arrange(Some(&sort(false)));
        assert_eq!(keys(&state), ["a", "b", "c"]);
    }

    #[test]
    fn a_range_between_two_rows_follows_the_order_they_are_shown_in() {
        let rows = [
            ("a", cell("3", Some(3.0))),
            ("b", cell("1", Some(1.0))),
            ("c", cell("2", Some(2.0))),
        ];
        let mut state = TableState::new(&table(&rows), 1);
        state.arrange(Some(&Sort {
            column: "c".to_owned(),
            descending: false,
        }));
        // Shown as b, c, a.
        assert_eq!(
            state.between("b", "a"),
            ["a", "b", "c"].map(str::to_owned).into_iter().collect()
        );
        assert_eq!(
            state.between("c", "b"),
            ["b", "c"].map(str::to_owned).into_iter().collect()
        );
        assert!(state.between("b", "missing").is_empty());
    }

    /// `cargo xtask bench vireo-workspace`: what the window does when the person sorts a table of
    /// ten thousand rows, which is all it does: the rows in sight are drawn by the list.
    #[test]
    #[ignore = "timing"]
    fn timing_sorting_ten_thousand_rows() {
        use std::time::Instant;

        let rows: Vec<(String, Cell)> = (0..10_000_u32)
            .map(|at| {
                (
                    format!("r{at}"),
                    cell(
                        &format!("name-{}", at.wrapping_mul(7919) % 10_000),
                        Some(f64::from(at.wrapping_mul(7919) % 1000)),
                    ),
                )
            })
            .collect();
        let rows: Vec<(&str, Cell)> = rows
            .iter()
            .map(|(key, cell)| (key.as_str(), cell.clone()))
            .collect();
        let mut state = TableState::new(&table(&rows), 1);
        let sort = Sort {
            column: "c".to_owned(),
            descending: false,
        };
        let started = Instant::now();
        state.arrange(Some(&sort));
        println!("10,000 rows: sort by a number {:?}", started.elapsed());
        let words: Vec<(&str, Cell)> = rows
            .iter()
            .map(|(key, cell)| {
                (
                    *key,
                    Cell {
                        number: None,
                        ..cell.clone()
                    },
                )
            })
            .collect();
        let mut state = TableState::new(&table(&words), 1);
        let started = Instant::now();
        state.arrange(Some(&sort));
        println!("10,000 rows: sort by words {:?}", started.elapsed());
    }
}
