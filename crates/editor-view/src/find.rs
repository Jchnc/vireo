//! Find and replace within one editor: a bar over its top right corner.

use std::ops::Range;

use vireo_editor_core::FindQuery;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{Input, InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::actions::{
    CloseFind, FindNext, FindPrevious, ReplaceAll, ReplaceNext, ToggleFindCase, ToggleFindRegex,
    ToggleFindWord,
};
use crate::view::EditorView;

pub(crate) const FIND_CONTEXT: &str = "FindBar";
const WIDTH: f32 = 440.0;
/// Buttons (22) and gaps (4) after the find field, less the two replace
/// buttons and their gaps: 6 * 22 + 74 + 7 * 4 - (2 * 22 + 3 * 4).
const REPLACE_SPACER: f32 = 178.0;

pub(crate) struct FindBar {
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    options: FindQuery,
    show_replace: bool,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
    error: Option<String>,
    _subscriptions: [Subscription; 2],
}

impl FindBar {
    /// The matches to draw and which one is current.
    pub(crate) fn highlights(&self) -> (&[Range<usize>], Option<usize>) {
        (&self.matches, self.current)
    }

    /// Whether a search is in progress.
    pub(crate) fn is_searching(&self) -> bool {
        !self.options.text.is_empty()
    }
}

/// "3 of 12", or what is wrong.
fn summary(bar: &FindBar) -> SharedString {
    if let Some(error) = &bar.error {
        return error.clone().into();
    }
    if bar.options.text.is_empty() {
        return "".into();
    }
    match (bar.current, bar.matches.len()) {
        (_, 0) => "No results".into(),
        (Some(current), total) => format!("{} of {total}", current + 1).into(),
        (None, total) => format!("{total} found").into(),
    }
}

impl EditorView {
    /// Opens the find bar, seeded with the selection when it is a short
    /// single line, and focuses its query.
    pub(crate) fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selection = {
            let editor = self.editor();
            let range = editor.selections().newest().range();
            let text = editor.buffer().slice(range).to_string();
            (!text.is_empty() && !text.contains('\n') && text.len() <= 200).then_some(text)
        };
        if self.find.is_none() {
            let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
            let query_events =
                cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => this.refresh_find(true, cx),
                        InputEvent::PressEnter { shift, .. } => {
                            this.step_match(!*shift, window, cx);
                        }
                        _ => {}
                    }
                });
            let replace_events = cx.subscribe_in(
                &replacement,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.replace_next(&ReplaceNext, window, cx);
                    }
                },
            );
            self.find = Some(FindBar {
                query,
                replacement,
                options: FindQuery::default(),
                show_replace: replace,
                matches: Vec::new(),
                current: None,
                error: None,
                _subscriptions: [query_events, replace_events],
            });
        }
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.show_replace |= replace;
        let query = bar.query.clone();
        let replacement = bar.replacement.clone();
        query.update(cx, |state, cx| {
            if let Some(text) = &selection {
                state.set_value(text.clone(), window, cx);
            }
            state.select_all(window, cx);
        });
        let target = if replace && selection.is_some() {
            replacement
        } else {
            query
        };
        let handle = target.focus_handle(cx);
        window.focus(&handle, cx);
        self.refresh_find(true, cx);
    }

    pub(crate) fn close_find(
        &mut self,
        _: &CloseFind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.take().is_some() {
            let handle = self.focus_handle(cx);
            window.focus(&handle, cx);
            cx.notify();
        }
    }

    /// Searches again after the query, an option or the text changed. With
    /// `follow`, the current match becomes the first one at or after the
    /// cursor.
    pub(crate) fn refresh_find(&mut self, follow: bool, cx: &mut Context<Self>) {
        let head = self.editor().selections().newest().range().start;
        let Some(options) = self.find.as_ref().map(|bar| FindQuery {
            text: bar.query.read(cx).value().to_string(),
            ..bar.options.clone()
        }) else {
            return;
        };
        let found = if options.text.is_empty() {
            Ok(Vec::new())
        } else {
            self.editor().find_all(&options)
        };
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        bar.options = options;
        match found {
            Ok(matches) => {
                bar.error = None;
                if follow || bar.current.is_none_or(|current| current >= matches.len()) {
                    bar.current = (!matches.is_empty())
                        .then(|| matches.iter().position(|m| m.start >= head).unwrap_or(0));
                }
                bar.matches = matches;
            }
            Err(err) => {
                bar.error = Some(err.message);
                bar.matches.clear();
                bar.current = None;
            }
        }
        cx.notify();
    }

    /// Moves to the next or previous match and selects it.
    fn step_match(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.find.as_mut() else {
            return;
        };
        let total = bar.matches.len();
        if total == 0 {
            return;
        }
        let next = match bar.current {
            Some(current) if forward => (current + 1) % total,
            Some(current) => (current + total - 1) % total,
            None => 0,
        };
        bar.current = Some(next);
        let range = bar.matches[next].clone();
        self.apply(window, cx, |editor| editor.select_match(range));
    }

    pub(crate) fn find_next(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            self.open_find(false, window, cx);
        }
        self.step_match(true, window, cx);
    }

    pub(crate) fn find_previous(
        &mut self,
        _: &FindPrevious,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.is_none() {
            self.open_find(false, window, cx);
        }
        self.step_match(false, window, cx);
    }

    fn toggle(&mut self, change: impl FnOnce(&mut FindQuery), cx: &mut Context<Self>) {
        if let Some(bar) = self.find.as_mut() {
            change(&mut bar.options);
            self.refresh_find(true, cx);
        }
    }

    pub(crate) fn toggle_case(
        &mut self,
        _: &ToggleFindCase,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(
            |options| options.case_sensitive = !options.case_sensitive,
            cx,
        );
    }

    pub(crate) fn toggle_word(
        &mut self,
        _: &ToggleFindWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(|options| options.whole_word = !options.whole_word, cx);
    }

    pub(crate) fn toggle_regex(
        &mut self,
        _: &ToggleFindRegex,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle(|options| options.regex = !options.regex, cx);
    }

    /// Replaces the current match and moves to the next one.
    pub(crate) fn replace_next(
        &mut self,
        _: &ReplaceNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let (Some(current), options) = (bar.current, bar.options.clone()) else {
            return;
        };
        let Some(range) = bar.matches.get(current).cloned() else {
            return;
        };
        let replacement = bar.replacement.read(cx).value().to_string();
        self.apply(window, cx, |editor| {
            editor.replace(&options, range, &replacement)
        });
        self.refresh_find(false, cx);
        if let Some(bar) = self.find.as_mut()
            && let Some(range) = bar
                .current
                .and_then(|current| bar.matches.get(current))
                .cloned()
        {
            self.apply(window, cx, |editor| editor.select_match(range));
        }
    }

    pub(crate) fn replace_all(
        &mut self,
        _: &ReplaceAll,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(bar) = self.find.as_ref() else {
            return;
        };
        let options = bar.options.clone();
        let replacement = bar.replacement.read(cx).value().to_string();
        self.apply(window, cx, |editor| {
            editor.replace_all(&options, &replacement)
        });
        self.refresh_find(true, cx);
    }

    pub(crate) fn render_find(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let show_replace = bar.show_replace;
        let replacement = bar.replacement.clone();
        let find_row = self.render_find_row(cx)?;
        let replace_row = show_replace.then(|| {
            h_flex()
                .gap_1()
                .pl(px(26.0))
                .child(find_field(&replacement, cx))
                .child(
                    icon_button("replace-next", IconName::Replace, "Replace (Enter)", false, cx)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.replace_next(&ReplaceNext, window, cx);
                        })),
                )
                .child(
                    icon_button(
                        "replace-all",
                        IconName::ReplaceAll,
                        "Replace All (Ctrl+Alt+Enter)",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.replace_all(&ReplaceAll, window, cx);
                    })),
                )
                // Keeps both fields the same width.
                .child(div().flex_none().w(px(REPLACE_SPACER)))
        });

        Some(
            v_flex()
                .id("find-bar")
                .key_context(FIND_CONTEXT)
                .on_action(cx.listener(Self::close_find))
                .on_action(cx.listener(Self::find_next))
                .on_action(cx.listener(Self::find_previous))
                .on_action(cx.listener(Self::toggle_case))
                .on_action(cx.listener(Self::toggle_word))
                .on_action(cx.listener(Self::toggle_regex))
                .on_action(cx.listener(Self::replace_all))
                // Hides the editor beneath from clicks, hovers and the wheel.
                .occlude()
                .absolute()
                .top(px(6.0))
                .right(px(18.0))
                .w(px(WIDTH))
                .p_1()
                .gap_1()
                .rounded(px(6.0))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_md()
                .text_size(px(13.0))
                .child(find_row)
                .children(replace_row)
                .into_any_element(),
        )
    }

    /// Match case, whole word and regular expression switches.
    fn render_toggles(options: &FindQuery, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        h_flex()
            .gap_1()
            .child(
                icon_button(
                    "find-case",
                    IconName::CaseSensitive,
                    "Match Case (Alt+C)",
                    options.case_sensitive,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_case(&ToggleFindCase, window, cx);
                })),
            )
            .child(
                icon_button(
                    "find-word",
                    IconName::WholeWord,
                    "Match Whole Word (Alt+W)",
                    options.whole_word,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_word(&ToggleFindWord, window, cx);
                })),
            )
            .child(
                icon_button(
                    "find-regex",
                    IconName::Regex,
                    "Use Regular Expression (Alt+R)",
                    options.regex,
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_regex(&ToggleFindRegex, window, cx);
                })),
            )
    }

    fn render_find_row(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let bar = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let options = bar.options.clone();
        let summary = summary(bar);
        let failed = bar.error.is_some();
        let chevron = if bar.show_replace {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        let query = bar.query.clone();
        Some(
            h_flex()
                .gap_1()
                .child(
                    icon_button(
                        "find-toggle-replace",
                        chevron,
                        "Toggle Replace (Ctrl+H)",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(bar) = this.find.as_mut() {
                            bar.show_replace = !bar.show_replace;
                            cx.notify();
                        }
                    })),
                )
                .child(find_field(&query, cx))
                .child(Self::render_toggles(&options, cx))
                .child(
                    div()
                        .flex_none()
                        .w(px(74.0))
                        .px_1()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_size(px(12.0))
                        .text_color(if failed {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(summary),
                )
                .child(
                    icon_button(
                        "find-previous",
                        IconName::ArrowUp,
                        "Previous Match (Shift+Enter)",
                        false,
                        cx,
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.step_match(false, window, cx)),
                    ),
                )
                .child(
                    icon_button(
                        "find-next",
                        IconName::ArrowDown,
                        "Next Match (Enter)",
                        false,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.step_match(true, window, cx))),
                )
                .child(
                    icon_button("find-close", IconName::X, "Close (Escape)", false, cx).on_click(
                        cx.listener(|this, _, window, cx| this.close_find(&CloseFind, window, cx)),
                    ),
                ),
        )
    }
}

fn icon_button(
    id: &'static str,
    icon: IconName,
    tip: &'static str,
    active: bool,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let (hover, active_bg) = (theme.list_hover, theme.list_active);
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(if active {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(active, |el| el.bg(active_bg))
        .hover(move |style| style.bg(hover))
        .child(Icon::new(icon).with_size(px(14.0)))
        .tooltip(vireo_ui::tooltip(tip))
}

fn find_field(input: &Entity<InputState>, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    div()
        .flex_1()
        .min_w_0()
        .h(px(26.0))
        .rounded(px(4.0))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            Input::new(input)
                .appearance(false)
                .bordered(false)
                .focus_bordered(false)
                .small(),
        )
}
