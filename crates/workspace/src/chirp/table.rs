//! A table of names and values, which the parameters, headers, form fields and variables of a
//! request are edited in: a row for each, a box to turn it off without losing it, and an empty
//! row at the end that becomes a row of its own as soon as it is typed in.

use vireo_chirp::draft::Pair;
use vireo_ui::form::{CheckField, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
};
use vireo_ui::zoom::zoomed;

/// How high a row is, at a zoom of one.
const ROW_HEIGHT: f32 = 28.0;

/// What the table tells whoever shows it.
pub(crate) enum TableEvent {
    /// A name, a value or a box changed, or a row was added or removed.
    Changed,
}

impl EventEmitter<TableEvent> for PairTable {}

struct Row {
    enabled: bool,
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// An editable list of [`Pair`]s.
pub(crate) struct PairTable {
    id: &'static str,
    key_hint: &'static str,
    value_hint: &'static str,
    rows: Vec<Row>,
}

impl PairTable {
    /// An empty table, with `key_hint` and `value_hint` in the fields of the rows.
    pub(crate) fn new(
        id: &'static str,
        key_hint: &'static str,
        value_hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut table = Self {
            id,
            key_hint,
            value_hint,
            rows: Vec::new(),
        };
        table.push_row(true, "", "", window, cx);
        table
    }

    /// The rows that hold something, as pairs.
    pub(crate) fn pairs(&self, cx: &vireo_ui::gpui::App) -> Vec<Pair> {
        self.rows
            .iter()
            .filter_map(|row| {
                let key = row.key.read(cx).value().to_string();
                let value = row.value.read(cx).value().to_string();
                (!key.is_empty() || !value.is_empty()).then_some(Pair {
                    enabled: row.enabled,
                    key,
                    value,
                })
            })
            .collect()
    }

    /// Shows `pairs` instead of what the table held, without telling that it changed.
    pub(crate) fn set_pairs(
        &mut self,
        pairs: &[Pair],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rows.clear();
        for pair in pairs {
            self.push_row(pair.enabled, &pair.key, &pair.value, window, cx);
        }
        self.push_row(true, "", "", window, cx);
        cx.notify();
    }

    fn push_row(
        &mut self,
        enabled: bool,
        key: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (key_hint, value_hint) = (self.key_hint, self.value_hint);
        let key_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(key_hint);
            state.set_value(key.to_owned(), window, cx);
            state
        });
        let value_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder(value_hint);
            state.set_value(value.to_owned(), window, cx);
            state
        });
        let watch = |input: &Entity<InputState>, cx: &mut Context<Self>, window: &mut Window| {
            let id = input.entity_id();
            cx.subscribe_in(
                input,
                window,
                move |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed(id, window, cx);
                    }
                },
            )
        };
        let subscriptions = vec![
            watch(&key_input, cx, window),
            watch(&value_input, cx, window),
        ];
        self.rows.push(Row {
            enabled,
            key: key_input,
            value: value_input,
            _subscriptions: subscriptions,
        });
    }

    /// Something was typed in the field `id`: the last row, once it holds something, makes a
    /// new empty one.
    fn typed(&mut self, id: vireo_ui::gpui::EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let last_is_the_one = self
            .rows
            .last()
            .is_some_and(|row| row.key.entity_id() == id || row.value.entity_id() == id);
        if last_is_the_one {
            self.push_row(true, "", "", window, cx);
        }
        cx.emit(TableEvent::Changed);
        cx.notify();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        // The empty row at the end stays.
        if index + 1 < self.rows.len() {
            self.rows.remove(index);
            cx.emit(TableEvent::Changed);
            cx.notify();
        }
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.enabled = !row.enabled;
            cx.emit(TableEvent::Changed);
            cx.notify();
        }
    }
}

impl Render for PairTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let last = self.rows.len().saturating_sub(1);
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let enabled = row.enabled;
            let group: SharedString = format!("{}-row-{index}", self.id).into();
            h_flex()
                .id(("pair-row", index))
                .group(group.clone())
                .h(zoomed(ROW_HEIGHT))
                .px_1()
                .gap_1()
                .items_center()
                .border_b_1()
                .border_color(theme.border.opacity(0.5))
                .child(
                    CheckField::new(("pair-enabled", index), enabled)
                        .size(FieldSize::Small)
                        .on_change(
                            cx.listener(move |this, _: &bool, _, cx| this.toggle(index, cx)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .opacity(if enabled { 1.0 } else { 0.5 })
                        .child(TextField::new(("pair-key", index), &row.key).bare(true)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .opacity(if enabled { 1.0 } else { 0.5 })
                        .child(TextField::new(("pair-value", index), &row.value).bare(true)),
                )
                .child(
                    div()
                        .w(zoomed(24.0))
                        .flex_none()
                        .when(index != last, |slot| {
                            slot.invisible()
                                .group_hover(group.clone(), vireo_ui::gpui::Styled::visible)
                                .child(
                                    IconButton::new(("pair-remove", index), IconName::X)
                                        .size(FieldSize::Small)
                                        .tooltip("Remove")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.remove(index, cx);
                                        })),
                                )
                        }),
                )
        });
        v_flex().id(self.id).w_full().children(rows)
    }
}
