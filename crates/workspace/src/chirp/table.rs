//! A table of names and values, which the parameters, headers, form fields and variables of a
//! request are edited in: a row for each, a box to turn it off without losing it, a button to
//! add one, and a way to edit them all as text. A table with no rows says what it is for and
//! offers the rows people add most, rather than showing an empty grid.

use vireo_chirp::draft::Pair;
use vireo_chirp::secrets::{is_plain_secret, placeholder_id};
use vireo_ui::form::{Button, ButtonKind, CheckField, FieldSize, IconButton, TextArea, TextField};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::zoom::{crisp, zoomed};

use super::bulk::{self, Separator};

/// How high a row is, at a zoom of one.
const ROW_HEIGHT: f32 = 30.0;

/// What a table is made of: how it calls its rows and what it offers an empty table.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    /// What a row is called, in the singular, in lower case: `header`.
    pub noun: &'static str,
    /// What to say of the table when it has no rows.
    pub about: &'static str,
    /// Shown in the empty name of a row.
    pub key_hint: &'static str,
    /// Shown in the empty value of a row.
    pub value_hint: &'static str,
    /// How the rows are written when they are edited as text.
    pub separator: Separator,
    /// Rows to offer an empty table, as a name and a value.
    pub suggestions: &'static [(&'static str, &'static str)],
    /// Whether the value of a row can be kept in the keychain, which a lock on the row does.
    pub keepable: bool,
}

/// What the table tells whoever shows it.
pub(crate) enum TableEvent {
    /// A name, a value or a box changed, or a row was added or removed.
    Changed,
    /// The lock of the row at this index was used to keep its value in the keychain.
    Keep(usize),
    /// The lock of the row at this index was used to take its value out of the keychain.
    Release(usize),
}

impl EventEmitter<TableEvent> for PairTable {}

struct Row {
    enabled: bool,
    key: Entity<InputState>,
    value: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// The rows written as text, while they are edited that way.
struct Text {
    state: Entity<TextareaState>,
    _subscription: Subscription,
}

/// An editable list of [`Pair`]s.
pub(crate) struct PairTable {
    id: &'static str,
    spec: Spec,
    rows: Vec<Row>,
    text: Option<Text>,
}

impl PairTable {
    /// An empty table.
    pub(crate) fn new(id: &'static str, spec: Spec) -> Self {
        Self {
            id,
            spec,
            rows: Vec::new(),
            text: None,
        }
    }

    /// The rows that hold something, as pairs.
    pub(crate) fn pairs(&self, cx: &vireo_ui::gpui::App) -> Vec<Pair> {
        if let Some(text) = &self.text {
            return bulk::from_text(&text.state.read(cx).value(), self.spec.separator);
        }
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

    /// The value of the row at `index`, as it is now.
    pub(crate) fn value_at(&self, index: usize, cx: &vireo_ui::gpui::App) -> Option<String> {
        let row = self.rows.get(index)?;
        Some(row.value.read(cx).value().to_string())
    }

    /// Puts `value` in the row at `index`, as if it was typed.
    pub(crate) fn set_value_at(
        &mut self,
        index: usize,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(row) = self.rows.get(index) {
            row.value.update(cx, |input, cx| {
                input.set_value(value.to_owned(), window, cx);
            });
            Self::changed(cx);
        }
    }

    /// Shows `pairs` instead of what the table held, without telling that it changed.
    pub(crate) fn set_pairs(
        &mut self,
        pairs: &[Pair],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(text) = &self.text {
            let written = bulk::to_text(pairs, self.spec.separator);
            text.state
                .update(cx, |state, cx| state.set_value(written, window, cx));
        }
        self.rows.clear();
        for pair in pairs {
            self.push_row(pair.enabled, &pair.key, &pair.value, window, cx);
        }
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
        let (key_hint, value_hint) = (self.spec.key_hint, self.spec.value_hint);
        let make = |hint: &'static str, text: &str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut state = InputState::new(window, cx).placeholder(hint);
                state.set_value(text.to_owned(), window, cx);
                state
            })
        };
        let key_input = make(key_hint, key, window, cx);
        let value_input = make(value_hint, value, window, cx);
        let watch = |input: &Entity<InputState>, cx: &mut Context<Self>, window: &mut Window| {
            cx.subscribe_in(input, window, move |_, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    Self::changed(cx);
                }
            })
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

    fn changed(cx: &mut Context<Self>) {
        cx.emit(TableEvent::Changed);
        cx.notify();
    }

    /// Adds a row, with `key` and `value` in it, and puts the cursor where there is something
    /// left to type.
    fn add(&mut self, key: &str, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.push_row(true, key, value, window, cx);
        if let Some(row) = self.rows.last() {
            let field = if key.is_empty() { &row.key } else { &row.value };
            let handle = field.focus_handle(cx);
            window.focus(&handle, cx);
        }
        Self::changed(cx);
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.rows.len() {
            self.rows.remove(index);
            Self::changed(cx);
        }
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get_mut(index) {
            row.enabled = !row.enabled;
            Self::changed(cx);
        }
    }

    /// Switches between the rows and the same rows as text.
    fn toggle_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.text.is_some() {
            let pairs = self.pairs(cx);
            self.text = None;
            self.set_pairs(&pairs, window, cx);
            return;
        }
        let written = bulk::to_text(&self.pairs(cx), self.spec.separator);
        let hint = match self.spec.separator {
            Separator::Colon => format!("Name: value, one {} to a line", self.spec.noun),
            Separator::Equals => format!("name=value, one {} to a line", self.spec.noun),
        };
        let state = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .placeholder(hint)
                .auto_grow(4, 16);
            state.set_value(written, window, cx);
            state
        });
        let subscription = cx.subscribe(&state, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                Self::changed(cx);
            }
        });
        let handle = state.focus_handle(cx);
        self.text = Some(Text {
            state,
            _subscription: subscription,
        });
        window.focus(&handle, cx);
        cx.notify();
    }

    /// The line over the rows: the names of the columns, or what the text is, and the switch
    /// between the two.
    fn render_head(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let label = |text: &'static str| {
            div()
                .text_size(zoomed(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(text.to_uppercase())
        };
        let editing_text = self.text.is_some();
        h_flex()
            .h(zoomed(26.0))
            .pl(zoomed(30.0))
            .pr_1()
            .gap_1()
            .items_center()
            .child(if editing_text {
                div().flex_1().child(label("Text")).into_any_element()
            } else if self.rows.is_empty() {
                div().flex_1().into_any_element()
            } else {
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().flex_1().min_w_0().child(label("Name")))
                    .child(div().flex_1().min_w_0().child(label("Value")))
                    .into_any_element()
            })
            .child(
                IconButton::new(
                    SharedString::from(format!("{}-text", self.id)),
                    if editing_text {
                        IconName::Rows3
                    } else {
                        IconName::TextAlignStart
                    },
                )
                .size(FieldSize::Small)
                .toggled(editing_text)
                .tooltip(if editing_text {
                    "Edit as Rows"
                } else {
                    "Edit as Text"
                })
                .on_click(cx.listener(|this, _, window, cx| this.toggle_text(window, cx))),
            )
            .into_any_element()
    }

    /// What stands in place of rows that are not there: what the table is for, and the rows
    /// that are added most.
    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let noun = self.spec.noun;
        let suggestions = self
            .spec
            .suggestions
            .iter()
            .enumerate()
            .map(|(at, (key, value))| {
                let (key, value) = (*key, *value);
                TabItem::new((SharedString::from(format!("{}-suggest", self.id)), at))
                    .shape(TabShape::Pill)
                    .label(if value.is_empty() {
                        key.to_owned()
                    } else {
                        format!("{key}: {value}")
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.add(key, value, window, cx)),
                    )
            });
        v_flex()
            .px_3()
            .py_4()
            .gap_3()
            .items_start()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_start()
                    .text_color(theme.muted_foreground)
                    .child(Icon::new(IconName::ListPlus).small().flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(zoomed(12.5))
                            .child(format!("No {noun}s yet. {}", self.spec.about)),
                    ),
            )
            .child(
                Button::new(
                    SharedString::from(format!("{}-add-first", self.id)),
                    format!("Add {noun}"),
                )
                .kind(ButtonKind::Secondary)
                .size(FieldSize::Small)
                .icon(IconName::Plus)
                .on_click(cx.listener(|this, _, window, cx| this.add("", "", window, cx))),
            )
            .when(!self.spec.suggestions.is_empty(), |column| {
                column.child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(zoomed(11.5))
                                .text_color(theme.muted_foreground)
                                .child("Or start from one of these"),
                        )
                        .child(h_flex().gap_1().flex_wrap().children(suggestions)),
                )
            })
            .into_any_element()
    }

    /// The lock of a row: closed and always there when its value is kept in the keychain, an
    /// open one that shows on hover when the value could be.
    fn render_locks(
        &self,
        index: usize,
        kept: bool,
        keepable: bool,
        group: &SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
        h_flex()
            .flex_none()
            .when(kept, |line| {
                line.child(
                    IconButton::new((id("release"), index), IconName::LockOpen)
                        .size(FieldSize::Small)
                        .tooltip("Take Out of Keychain")
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(TableEvent::Release(index));
                        })),
                )
            })
            .when(keepable, |line| {
                line.child(
                    div()
                        .invisible()
                        .group_hover(group.clone(), vireo_ui::gpui::Styled::visible)
                        .child(
                            IconButton::new((id("keep"), index), IconName::Lock)
                                .size(FieldSize::Small)
                                .tooltip("Keep in Keychain")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(TableEvent::Keep(index));
                                })),
                        ),
                )
            })
            .into_any_element()
    }

    fn render_rows(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = self.rows.iter().enumerate().map(|(index, row)| {
            let enabled = row.enabled;
            let value = row.value.read(cx).value().to_string();
            let kept = self.spec.keepable && placeholder_id(&value).is_some();
            // A part that starts with @ is the path of a file, which is not kept.
            let keepable =
                self.spec.keepable && !kept && is_plain_secret(&value) && !value.starts_with('@');
            let id = |part: &str| SharedString::from(format!("{}-{part}", self.id));
            let group = id(&format!("row-{index}"));
            h_flex()
                .id((id("row"), index))
                .group(group.clone())
                .h(crisp(ROW_HEIGHT))
                .px_1()
                .gap_1()
                .items_center()
                .border_b_1()
                .border_color(theme.border.opacity(0.5))
                .hover(|style| style.bg(theme.list_hover.opacity(0.5)))
                .child(
                    CheckField::new((id("on"), index), enabled)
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
                        .child(
                            TextField::new((id("key"), index), &row.key)
                                .size(FieldSize::Small)
                                .bare(true),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .opacity(if enabled { 1.0 } else { 0.5 })
                        .child(if kept {
                            kept_value(&theme)
                        } else {
                            TextField::new((id("value"), index), &row.value)
                                .size(FieldSize::Small)
                                .bare(true)
                                .into_any_element()
                        }),
                )
                .child(self.render_locks(index, kept, keepable, &group, cx))
                .child(
                    div()
                        .flex_none()
                        .invisible()
                        .group_hover(group, vireo_ui::gpui::Styled::visible)
                        .child(
                            IconButton::new((id("remove"), index), IconName::Trash)
                                .size(FieldSize::Small)
                                .tooltip("Remove")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove(index, cx);
                                })),
                        ),
                )
        });
        v_flex()
            .w_full()
            .children(rows)
            .child(
                h_flex().px_1().py_1p5().child(
                    Button::new(
                        SharedString::from(format!("{}-add", self.id)),
                        format!("Add {}", self.spec.noun),
                    )
                    .kind(ButtonKind::Ghost)
                    .size(FieldSize::Small)
                    .icon(IconName::Plus)
                    .on_click(cx.listener(|this, _, window, cx| this.add("", "", window, cx))),
                ),
            )
            .into_any_element()
    }
}

/// What stands where the value of a row that is kept in the keychain would be.
fn kept_value(theme: &vireo_ui::gpui::component::Theme) -> AnyElement {
    h_flex()
        .h(zoomed(24.0))
        .px_2()
        .gap_1p5()
        .items_center()
        .text_size(zoomed(12.0))
        .text_color(theme.muted_foreground)
        .child(Icon::new(IconName::Lock).small())
        .child("Kept in your keychain")
        .into_any_element()
}

impl Render for PairTable {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body: AnyElement = match &self.text {
            Some(text) => div()
                .px_2()
                .pb_2()
                .child(
                    TextArea::new(
                        SharedString::from(format!("{}-lines", self.id)),
                        &text.state,
                    )
                    .size(FieldSize::Small),
                )
                .into_any_element(),
            None if self.rows.is_empty() => self.render_empty(cx),
            None => self.render_rows(cx),
        };
        v_flex()
            .id(self.id)
            .w_full()
            .child(self.render_head(cx))
            .child(body)
    }
}
