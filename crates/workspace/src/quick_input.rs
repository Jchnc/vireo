//! A small input panel that hangs below the title bar, like quick open:
//! the command palette, picking a host or a language, typing a remote
//! folder, entering a password.

use std::ops::Range;

use vireo_ui::FileIcon;
use vireo_ui::form::{CheckField, FieldSize, IconButton, SearchField, TextField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled, StyledText, Subscription, UniformListScrollHandle, Window, actions, div, px,
    uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::tip::{Tip, Tipped};

const KEY_CONTEXT: &str = "QuickInput";
const WIDTH: f32 = 600.0;
const INPUT_HEIGHT: f32 = 40.0;
const ROW_HEIGHT: f32 = FieldSize::Medium.height();
const LIST_INSET: f32 = 4.0;
const VISIBLE_ROWS: usize = 12;
/// Ids reserved for the buttons of one row.
const ACTION_IDS: usize = 8;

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
#[derive(Clone, Default)]
pub(crate) struct QuickItem {
    /// Drawn before the label, muted, when the rows of a list tell kinds apart.
    pub icon: Option<IconName>,
    /// The icon of a file, in its hue, drawn in place of [`Self::icon`].
    pub file_icon: Option<FileIcon>,
    /// Main text, matched against what is typed. A `Category: ` prefix is
    /// drawn muted.
    pub label: SharedString,
    /// Secondary text after the label, such as `user@host`. It stays whole
    /// and a long label is cut off with an ellipsis instead.
    pub detail: SharedString,
    /// Shortcut drawn as key caps on the right, such as `Ctrl+K Ctrl+O`.
    pub keys: Option<SharedString>,
    /// Fixed-width cells at the end of the row, in place of the shortcut.
    /// The same cell of every row lines up, so they suit tabular details.
    pub columns: Vec<QuickColumn>,
    /// Shown on hover, for a label that may be cut off.
    pub tooltip: Option<SharedString>,
    /// Buttons over the end of the row while the pointer is on it, each
    /// reported as [`QuickInputEvent::Action`] with its place in this list.
    pub actions: Vec<QuickAction>,
}

/// A button of a row, see [`QuickItem::actions`].
#[derive(Clone)]
pub(crate) struct QuickAction {
    pub icon: IconName,
    /// What the button does, shown when the pointer rests on it.
    pub tooltip: SharedString,
}

impl QuickAction {
    pub(crate) fn new(icon: IconName, tooltip: impl Into<SharedString>) -> Self {
        Self {
            icon,
            tooltip: tooltip.into(),
        }
    }
}

/// One cell of the end of a row, see [`QuickItem::columns`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuickColumn {
    pub text: SharedString,
    /// Width in pixels; longer text is cut off with an ellipsis.
    pub width: f32,
    /// Drawn in the monospace font, as an identifier is.
    pub mono: bool,
    /// Aligned to the end of the cell, as a date is.
    pub end: bool,
    pub tone: Tone,
}

/// The color of a cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tone {
    #[default]
    Muted,
    /// Lines added, as the comparison view colors them.
    Added,
    /// Lines removed.
    Removed,
}

impl QuickColumn {
    /// A cell of `width` pixels with `text` at its start.
    pub(crate) fn new(text: impl Into<SharedString>, width: f32) -> Self {
        Self {
            text: text.into(),
            width,
            mono: false,
            end: false,
            tone: Tone::Muted,
        }
    }

    /// Draws the text in the color of added lines.
    pub(crate) fn added(mut self) -> Self {
        self.tone = Tone::Added;
        self
    }

    /// Draws the text in the color of removed lines.
    pub(crate) fn removed(mut self) -> Self {
        self.tone = Tone::Removed;
        self
    }

    /// Draws the text in the monospace font.
    pub(crate) fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// Aligns the text to the end of the cell.
    pub(crate) fn end(mut self) -> Self {
        self.end = true;
        self
    }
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
    /// Shown when nothing matches; defaults to "No matching results".
    pub empty_text: Option<SharedString>,
    /// Choice highlighted when the panel opens, when nothing is typed.
    pub highlighted: Option<usize>,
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
    /// A button of a row was clicked: the panel closes, and a picker that
    /// stays open shows itself again.
    Action { item: usize, action: usize },
    /// The highlighted choice changed, for pickers that preview it.
    Highlighted(usize),
}

enum Row {
    Free(SharedString),
    /// A choice with the byte ranges of its label that matched the query.
    Item(usize, Vec<Range<usize>>),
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

fn is_boundary(previous: Option<char>, current: char) -> bool {
    match previous {
        None => true,
        Some(previous) => {
            !previous.is_alphanumeric() || (previous.is_lowercase() && current.is_uppercase())
        }
    }
}

/// Fuzzy match of `query` against `text`: every query character must
/// appear in order, case-insensitively. Matches at word starts and runs of
/// consecutive characters score higher. Returns the score and the matched
/// byte ranges, merged.
fn fuzzy_match(query: &str, text: &str) -> Option<(i64, Vec<Range<usize>>)> {
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut score = 0_i64;
    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut next = 0;
    let mut last_match: Option<usize> = None;
    for &wanted in &query {
        // Prefer the next occurrence at a word start, so "fs" in
        // "File: Save" lands on both capitals rather than on "File".
        let candidates =
            (next..chars.len()).filter(|&i| chars[i].1.to_lowercase().eq(std::iter::once(wanted)));
        let mut first = None;
        let mut at_boundary = None;
        for i in candidates {
            first.get_or_insert(i);
            let previous = i.checked_sub(1).map(|p| chars[p].1);
            if last_match == Some(i.wrapping_sub(1)) {
                at_boundary = Some(i);
                break;
            }
            if is_boundary(previous, chars[i].1) {
                at_boundary = Some(i);
                break;
            }
        }
        let i = at_boundary.or(first)?;
        let previous = i.checked_sub(1).map(|p| chars[p].1);
        if last_match.is_some_and(|last| last + 1 == i) {
            score += 8;
        } else if is_boundary(previous, chars[i].1) {
            score += 10;
        } else {
            score += 1;
        }
        if let Some(last) = last_match {
            score -= i64::try_from(i - last - 1).unwrap_or(i64::MAX).min(10);
        }
        let (start, c) = chars[i];
        let end = start + c.len_utf8();
        match ranges.last_mut() {
            Some(range) if range.end == start => range.end = end,
            _ => ranges.push(start..end),
        }
        last_match = Some(i);
        next = i + 1;
    }
    Some((score, ranges))
}

/// [`fuzzy_match`] of the whole query, or failing that of each of its
/// words on its own, in any order, so "restart server" also finds
/// "Server: Restart". Out-of-order matches score lower.
pub(crate) fn match_text(query: &str, text: &str) -> Option<(i64, Vec<Range<usize>>)> {
    if let Some(found) = fuzzy_match(query, text) {
        return Some(found);
    }
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    let mut score = -10;
    let mut ranges: Vec<Range<usize>> = Vec::new();
    for word in words {
        let (word_score, word_ranges) = fuzzy_match(word, text)?;
        score += word_score;
        ranges.extend(word_ranges);
    }
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    Some((score, merged))
}

/// Choices matching `query`, best first; ties keep the given order.
fn filter(items: &[QuickItem], query: &str) -> Vec<(usize, Vec<Range<usize>>)> {
    if query.trim().is_empty() {
        return (0..items.len()).map(|index| (index, Vec::new())).collect();
    }
    let mut matches: Vec<(i64, usize, Vec<Range<usize>>)> = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| {
            if let Some((score, ranges)) = match_text(query, &item.label) {
                Some((score, index, ranges))
            } else {
                // The detail, the shortcut or a cell can still find a
                // choice, without highlights.
                let detail = match_text(query, &item.detail).map(|(score, _)| score - 20);
                let keys = item
                    .keys
                    .as_ref()
                    .and_then(|keys| match_text(query, keys))
                    .map(|(score, _)| score - 30);
                let cells = item
                    .columns
                    .iter()
                    .filter_map(|column| match_text(query, &column.text))
                    .map(|(score, _)| score - 25)
                    .max();
                detail
                    .max(keys)
                    .max(cells)
                    .map(|score| (score, index, Vec::new()))
            }
        })
        .collect();
    matches.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    matches
        .into_iter()
        .map(|(_, index, ranges)| (index, ranges))
        .collect()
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
        if let Some(item) = this.options.highlighted
            && let Some(row) = this
                .rows
                .iter()
                .position(|row| matches!(row, Row::Item(index, _) if *index == item))
        {
            this.selected = row;
            this.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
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
            .any(|(index, _)| self.options.items[*index].label.as_ref() == text.trim());
        self.rows = Vec::new();
        if let Some(hint) = &self.options.free_text
            && !text.trim().is_empty()
            && !exact
        {
            self.rows.push(Row::Free(hint.clone()));
        }
        self.rows.extend(
            matches
                .into_iter()
                .map(|(index, ranges)| Row::Item(index, ranges)),
        );
        self.selected = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.report_highlight(cx);
        cx.notify();
    }

    fn report_highlight(&self, cx: &mut Context<Self>) {
        if let Some(Row::Item(item, _)) = self.rows.get(self.selected) {
            cx.emit(QuickInputEvent::Highlighted(*item));
        }
    }

    fn confirm_row(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        let text = self.text(cx);
        let item = match index.and_then(|index| self.rows.get(index)) {
            Some(Row::Item(item, _)) => Some(*item),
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

    fn run_action(&mut self, item: usize, action: usize, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(QuickInputEvent::Action { item, action });
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(QuickInputEvent::Dismissed);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.selected = (self.selected + 1) % self.rows.len();
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            self.report_highlight(cx);
            cx.notify();
        }
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if !self.rows.is_empty() {
            self.selected = self.selected.checked_sub(1).unwrap_or(self.rows.len() - 1);
            self.scroll
                .scroll_to_item(self.selected, ScrollStrategy::Nearest);
            self.report_highlight(cx);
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
        let text = self.text(cx);
        range
            .filter_map(|index| {
                let (label, ranges, item) = match self.rows.get(index)? {
                    Row::Free(hint) => (
                        SharedString::from(text.trim().to_owned()),
                        Vec::new(),
                        QuickItem {
                            detail: hint.clone(),
                            ..QuickItem::default()
                        },
                    ),
                    Row::Item(item, ranges) => {
                        let item = &self.options.items[*item];
                        (item.label.clone(), ranges.clone(), item.clone())
                    }
                };
                let QuickItem {
                    icon,
                    file_icon,
                    detail,
                    keys,
                    columns,
                    tooltip,
                    actions,
                    ..
                } = item;
                // Free text has no index of its own to report.
                let item_index = match self.rows.get(index)? {
                    Row::Item(item, _) => Some(*item),
                    Row::Free(_) => None,
                };
                let row = ListRow::new(("quick-row", index))
                    .size(FieldSize::Medium)
                    .w_full()
                    .selected(index == self.selected)
                    .when_some(icon, ListRow::icon)
                    .when_some(file_icon, ListRow::file_icon)
                    .label(label_text(&label, &ranges, cx))
                    .when(!detail.is_empty(), |row| row.detail(detail).keep_detail())
                    .when_some(keys, |row, keys| {
                        row.trailing(vireo_ui::Shortcut::new(&keys).small())
                    })
                    .when(!columns.is_empty(), |row| {
                        row.trailing(render_columns(&columns, cx))
                    })
                    .actions(row_buttons(index, item_index, actions, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_row(Some(index), cx);
                    }));
                // The text as written: a subject is never read as key caps.
                Some(match tooltip {
                    Some(tip) => {
                        Tipped::new(("quick-tip", index), Tip::new(tip), row).into_any_element()
                    }
                    None => row.into_any_element(),
                })
            })
            .collect()
    }
}

/// The buttons of a row, which close the panel and say which was clicked.
fn row_buttons(
    row: usize,
    item: Option<usize>,
    actions: Vec<QuickAction>,
    cx: &mut Context<QuickInput>,
) -> Vec<IconButton> {
    let Some(item) = item else {
        return Vec::new();
    };
    actions
        .into_iter()
        .enumerate()
        .map(|(action, QuickAction { icon, tooltip })| {
            IconButton::new(("quick-action", row * ACTION_IDS + action), icon)
                .row()
                .tooltip(tooltip)
                .on_click(cx.listener(move |this, _, _, cx| {
                    // The row under the button must not take the click as its own.
                    cx.stop_propagation();
                    this.run_action(item, action, cx);
                }))
        })
        .collect()
}

/// The cells at the end of a row, each as wide as it asks.
fn render_columns(columns: &[QuickColumn], cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    h_flex().gap_2p5().children(columns.iter().map(|column| {
        div()
            .flex_none()
            .w(px(column.width))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_size(px(11.5))
            .text_color(match column.tone {
                Tone::Muted => theme.muted_foreground,
                Tone::Added => theme.success,
                Tone::Removed => theme.danger,
            })
            .when(column.mono, |cell| {
                cell.font_family(theme.mono_font_family.clone())
            })
            .when(column.end, Styled::text_right)
            .child(column.text.clone())
    }))
}

/// The label with a muted `Category: ` prefix and the matched characters
/// emphasized.
pub(crate) fn label_text(label: &SharedString, matched: &[Range<usize>], cx: &App) -> StyledText {
    let theme = cx.theme();
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let prefix_end = label.find(": ").map(|at| at + 1);
    // Highlights must not overlap, so the prefix is split around matches.
    let mut cursor = 0;
    let muted = HighlightStyle {
        color: Some(theme.muted_foreground),
        ..HighlightStyle::default()
    };
    let strong = HighlightStyle {
        color: Some(theme.primary),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    for range in matched {
        if let Some(end) = prefix_end
            && cursor < range.start.min(end)
        {
            highlights.push((cursor..range.start.min(end), muted));
        }
        highlights.push((range.clone(), strong));
        cursor = range.end;
    }
    if let Some(end) = prefix_end
        && cursor < end
    {
        highlights.push((cursor..end, muted));
    }
    StyledText::new(label.clone()).with_highlights(highlights)
}

impl QuickInput {
    fn render_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let has_list = !self.options.items.is_empty() || self.options.free_text.is_some();
        if self.rows.is_empty() {
            (has_list && !self.text(cx).trim().is_empty()).then(|| {
                div()
                    .h(px(ROW_HEIGHT))
                    .px(px(10.0 + LIST_INSET))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(theme.muted_foreground)
                    .child(
                        self.options
                            .empty_text
                            .clone()
                            .unwrap_or_else(|| "No matching results".into()),
                    )
                    .into_any_element()
            })
        } else {
            let rows = self.rows.len().min(VISIBLE_ROWS);
            #[expect(clippy::cast_precision_loss, reason = "a handful of rows")]
            let height = rows as f32 * ROW_HEIGHT;
            Some(
                div()
                    .w_full()
                    .p(px(LIST_INSET))
                    .child(
                        uniform_list(
                            "quick-input-rows",
                            self.rows.len(),
                            cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
                        )
                        .track_scroll(&self.scroll)
                        .h(px(height)),
                    )
                    .into_any_element(),
            )
        }
    }

    fn render_remember(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let theme = cx.theme().clone();
        self.options.remember.is_some().then(|| {
            h_flex()
                .px_3()
                .py_2()
                .border_t_1()
                .border_color(theme.border)
                .child(
                    CheckField::new("quick-remember", self.remember)
                        .label("Remember in the system keychain")
                        .size(FieldSize::Small)
                        .on_change(cx.listener(|this, checked: &bool, _, cx| {
                            this.remember = *checked;
                            cx.notify();
                        })),
                )
        })
    }
}

/// The text field of a palette, `height` tall: no frame, since the palette
/// is the frame. A magnifier leads it when `search` is set; a field for a
/// secret has none.
pub(crate) fn palette_field(
    id: &'static str,
    input: &Entity<InputState>,
    search: bool,
    height: f32,
) -> AnyElement {
    if search {
        SearchField::new(id, input)
            .size(FieldSize::Large)
            .bare(true)
            .clearable(false)
            .text_size(px(13.5))
            .h(px(height))
            .into_any_element()
    } else {
        TextField::new(id, input)
            .size(FieldSize::Large)
            .bare(true)
            .text_size(px(13.5))
            .h(px(height))
            .into_any_element()
    }
}

impl Render for QuickInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let input = palette_field(
            "quick-input",
            &self.input,
            !self.options.masked,
            INPUT_HEIGHT - 1.0,
        );

        let list = self.render_list(cx);
        let remember = self.render_remember(cx);

        v_flex()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::cancel))
            // A modal: clicks and the wheel never reach what it covers.
            .occlude()
            .w(px(WIDTH))
            .overflow_hidden()
            .rounded(px(8.0))
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .text_size(px(13.0))
            .shadow_lg()
            .when_some(self.options.title.clone(), |el, title| {
                el.child(
                    div()
                        .px_3()
                        .pt_2p5()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(title),
                )
            })
            .child(
                div()
                    .h(px(INPUT_HEIGHT))
                    .w_full()
                    .flex_none()
                    .px_1()
                    .when(list.is_some(), |el| {
                        el.border_b_1().border_color(theme.border)
                    })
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
            ..QuickItem::default()
        }
    }

    #[test]
    fn word_starts_win() {
        let (_, ranges) = fuzzy_match("fs", "File: Save").expect("matches");
        assert_eq!(ranges, [0..1, 6..7]);
        let (_, ranges) = fuzzy_match("save", "File: Save As").expect("matches");
        assert_eq!(ranges, vec![6..10]);
        assert!(fuzzy_match("xyz", "File: Save").is_none());
        let (_, ranges) =
            match_text("restart lang", "Language Servers: Restart").expect("words match");
        assert_eq!(ranges, vec![0..4, 18..25]);
        assert!(match_text("restart xyz", "Language Servers: Restart").is_none());
    }

    #[test]
    fn better_matches_rank_first() {
        let items = [
            item("Editor: Select All", ""),
            item("File: Save", ""),
            item("File: Save As…", ""),
            item("Tabs: Close Saved", ""),
        ];
        let order: Vec<usize> = filter(&items, "save").into_iter().map(|(i, _)| i).collect();
        assert_eq!(order[..2], [1, 2]);
        assert!(!order.contains(&0));
        let all: Vec<usize> = filter(&items, "").into_iter().map(|(i, _)| i).collect();
        assert_eq!(all, [0, 1, 2, 3]);
    }

    #[test]
    fn detail_finds_without_highlights() {
        let items = [
            item("staging", "deploy@10.0.0.2"),
            item("prod", "root@example.com"),
        ];
        assert_eq!(filter(&items, "example"), [(1, Vec::new())]);
    }

    #[test]
    fn shortcuts_find_their_choice() {
        let mut duplicate = item("Editor: Duplicate Lines", "");
        duplicate.keys = Some("Ctrl+Shift+D".into());
        let items = [item("Editor: Undo", ""), duplicate];
        assert_eq!(filter(&items, "ctrl+shift+d"), [(1, Vec::new())]);
        assert_eq!(filter(&items, "ctrl shift d"), [(1, Vec::new())]);
        assert_eq!(filter(&items, "undo")[0].0, 0);
    }

    #[test]
    fn the_cells_of_a_row_find_it() {
        let mut saved = item("3 min ago", "");
        saved.columns = vec![QuickColumn::new("Saved", 60.0)];
        let mut reloaded = item("1 hr ago", "");
        reloaded.columns = vec![QuickColumn::new("Reloaded", 60.0)];
        let items = [saved, reloaded];
        assert_eq!(filter(&items, "reload"), [(1, Vec::new())]);
        // The label still ranks first and shows its highlights.
        assert_eq!(filter(&items, "min")[0].0, 0);
        let ranges = &filter(&items, "min")[0].1;
        assert_eq!((ranges.len(), ranges[0].clone()), (1, 2..5));
    }

    #[test]
    fn cells_take_the_tone_they_ask_for() {
        assert_eq!(QuickColumn::new("a", 1.0).tone, Tone::Muted);
        assert_eq!(QuickColumn::new("+3", 1.0).added().tone, Tone::Added);
        assert_eq!(QuickColumn::new("-1", 1.0).removed().tone, Tone::Removed);
    }

    #[test]
    fn unicode_ranges_stay_on_char_boundaries() {
        let (_, ranges) = fuzzy_match("ñu", "Año: ñu").expect("matches");
        let text = "Año: ñu";
        for range in ranges {
            assert!(text.is_char_boundary(range.start) && text.is_char_boundary(range.end));
        }
    }
}
