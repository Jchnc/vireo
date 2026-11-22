//! A small input panel that hangs below the title bar, like quick open:
//! picking a host, typing a remote folder, entering a password.

use std::ops::Range;

use vireo_ui::gpui;
use vireo_ui::gpui::component::input::{Input, InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, UniformListScrollHandle,
    Window, actions, div, px, uniform_list,
};

const KEY_CONTEXT: &str = "QuickInput";
const WIDTH: f32 = 560.0;
const INPUT_HEIGHT: f32 = 36.0;
const ROW_HEIGHT: f32 = 28.0;
const VISIBLE_ROWS: usize = 10;

actions!(quick_input, [SelectNext, SelectPrevious, Confirm, Cancel]);

/// Registers the panel's key bindings. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

/// One choice in the list under the input.
#[derive(Clone)]
pub(crate) struct QuickItem {
    pub label: SharedString,
    pub detail: SharedString,
}

/// What the panel shows and accepts.
#[derive(Default)]
pub(crate) struct QuickInputOptions {
    /// Line above the input naming what is asked.
    pub title: Option<SharedString>,
    pub placeholder: SharedString,
    pub initial: String,
    /// Hide the typed characters.
    pub masked: bool,
    /// Choices filtered by the typed text.
    pub items: Vec<QuickItem>,
    /// When set, typed text that matches no choice can be confirmed as is,
    /// and this describes it in the list (such as "Connect").
    pub free_text: Option<SharedString>,
    /// Shows a "Remember" check box with this initial state.
    pub remember: Option<bool>,
}

/// How the panel closed.
pub(crate) enum QuickInputEvent {
    /// Enter, or a click on a row. `item` is the chosen choice, `None` for
    /// free text.
    Confirmed {
        text: String,
        item: Option<usize>,
        remember: bool,
    },
    /// Escape, or focus moved elsewhere.
    Dismissed,
}

enum Row {
    Free(SharedString),
    Item(usize),
}

pub(crate) struct QuickInput {
    options: QuickInputOptions,
    input: Entity<InputState>,
    rows: Vec<Row>,
    selected: usize,
    remember: bool,
    scroll: UniformListScrollHandle,
    finished: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<QuickInputEvent> for QuickInput {}

impl Focusable for QuickInput {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// Indices of `items` whose label or detail contains `query`, label
/// prefixes first.
fn filter(items: &[QuickItem], query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return (0..items.len()).collect();
    }
    let mut prefix = Vec::new();
    let mut contains = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let label = item.label.to_lowercase();
        if label.starts_with(&query) {
            prefix.push(index);
        } else if label.contains(&query) || item.detail.to_lowercase().contains(&query) {
            contains.push(index);
        }
    }
    prefix.extend(contains);
    prefix
}

impl QuickInput {
    pub(crate) fn new(
        options: QuickInputOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder(options.placeholder.clone())
                .masked(options.masked);
            state.set_value(options.initial.clone(), window, cx);
            state
        });
        let changed = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh(cx);
            }
        });
        let handle = input.focus_handle(cx);
        let blurred = cx.on_focus_out(&handle, window, |this, _, _, cx| this.dismiss(cx));
        let mut this = Self {
            remember: options.remember.unwrap_or(false),
            options,
            input,
            rows: Vec::new(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            finished: false,
            _subscriptions: [changed, blurred],
        };
        this.refresh(cx);
        this
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let text = self.text(cx);
        let matches = filter(&self.options.items, &text);
        let exact = matches
            .iter()
            .any(|&index| self.options.items[index].label.as_ref() == text.trim());
        self.rows = Vec::new();
        if let Some(hint) = &self.options.free_text
            && !text.trim().is_empty()
            && !exact
        {
            self.rows.push(Row::Free(hint.clone()));
        }
        self.rows.extend(matches.into_iter().map(Row::Item));
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn confirm_row(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        let text = self.text(cx);
        let item = match index.and_then(|index| self.rows.get(index)) {
            Some(Row::Item(item)) => Some(*item),
            Some(Row::Free(_)) => None,
            // With no list, Enter confirms the text itself.
            None if self.options.items.is_empty() => None,
            None => return,
        };
        self.finished = true;
        cx.emit(QuickInputEvent::Confirmed {
            text,
            item,
            remember: self.remember,
        });
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(QuickInputEvent::Dismissed);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected + 1 < self.rows.len() {
            self.selected += 1;
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.selected > 0 {
            self.selected -= 1;
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let row = (!self.rows.is_empty()).then_some(self.selected);
        self.confirm_row(row, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        let text = self.text(cx);
        range
            .filter_map(|index| {
                let (label, detail): (SharedString, SharedString) = match self.rows.get(index)? {
                    Row::Free(hint) => (text.trim().to_owned().into(), hint.clone()),
                    Row::Item(item) => {
                        let item = &self.options.items[*item];
                        (item.label.clone(), item.detail.clone())
                    }
                };
                let selected = index == self.selected;
                let hover = theme.list_hover;
                Some(
                    h_flex()
                        .id(("quick-row", index))
                        .h(px(ROW_HEIGHT))
                        .px_2()
                        .gap_3()
                        .rounded(px(4.0))
                        .when(selected, |el| el.bg(theme.list_active))
                        .when(!selected, |el| el.hover(move |style| style.bg(hover)))
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(theme.foreground)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .text_size(px(12.0))
                                .text_color(theme.muted_foreground)
                                .child(detail),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm_row(Some(index), cx);
                        })),
                )
            })
            .collect()
    }
}

impl Render for QuickInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let input = Styled::h(
            Input::new(&self.input)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false),
            px(INPUT_HEIGHT - 1.0),
        )
        .text_size(px(13.0));

        let list = (!self.rows.is_empty()).then(|| {
            let rows = self.rows.len().min(VISIBLE_ROWS);
            #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
            let height = rows as f32 * ROW_HEIGHT;
            div().w_full().p_1().child(
                uniform_list(
                    "quick-input-rows",
                    self.rows.len(),
                    cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
                )
                .track_scroll(&self.scroll)
                .h(px(height)),
            )
        });

        let remember = self.options.remember.is_some().then(|| {
            let checked = self.remember;
            h_flex()
                .id("quick-remember")
                .px_3()
                .py_2()
                .gap_2()
                .border_t_1()
                .border_color(theme.border)
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .size(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(if checked { theme.primary } else { theme.border })
                        .when(checked, |el| {
                            el.bg(theme.primary).child(
                                Icon::new(IconName::Check)
                                    .with_size(px(11.0))
                                    .text_color(theme.primary_foreground),
                            )
                        }),
                )
                .child("Remember in the system keychain")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.remember = !this.remember;
                    cx.notify();
                }))
        });

        v_flex()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            .w(px(WIDTH))
            .overflow_hidden()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .when_some(self.options.title.clone(), |el, title| {
                el.child(
                    div()
                        .px_3()
                        .pt_2()
                        .text_size(px(12.0))
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
            })
            .child(
                div()
                    .h(px(INPUT_HEIGHT))
                    .w_full()
                    .flex_none()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(input),
            )
            .children(list)
            .children(remember)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, detail: &str) -> QuickItem {
        QuickItem {
            label: label.to_owned().into(),
            detail: detail.to_owned().into(),
        }
    }

    #[test]
    fn labels_starting_with_the_query_come_first() {
        let items = [
            item("staging", "deploy@10.0.0.2"),
            item("prod", "root@example.com"),
            item("dev-box", "me@dev.example.com"),
        ];
        assert_eq!(filter(&items, "dev"), [2]);
        assert_eq!(filter(&items, "example"), [1, 2]);
        assert_eq!(filter(&items, "s"), [0]);
        assert_eq!(filter(&items, ""), [0, 1, 2]);
    }
}
