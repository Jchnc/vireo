//! The settings tab: every setting as a row with a control, written to
//! `settings.json` as it is changed.
//!
//! The file stays the source of truth. The view reads it again when it
//! changes on disk or is saved from an editor, and writes only the values
//! that differ from the defaults, so the file stays as short as the user
//! keeps it.

use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Number, Value};
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::button::{Button, ButtonVariants as _};
use vireo_ui::gpui::component::input::{
    Input, InputEvent, InputState, NumberInput, NumberInputEvent, StepAction,
};
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::searchable_list::SearchableListItem;
use vireo_ui::gpui::component::select::{Select, SelectEvent, SelectState};
use vireo_ui::gpui::component::switch::Switch;
use vireo_ui::gpui::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Theme, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task, Window, div,
    px,
};

use crate::actions::{OpenKeybindingsFile, OpenSettingsJson, SelectTheme, ShowKeybindings};
use crate::settings::catalogue::{CATALOGUE, Kind, Section, SettingSpec, groups, matches_query};
use crate::settings::document::{Document, default_of};
use crate::settings::settings_path;

/// Pause after the last keystroke in a field before it is written.
const WRITE_DELAY: Duration = Duration::from_millis(400);

/// How often the file is looked at for changes made by other programs.
const POLL_INTERVAL: Duration = Duration::from_secs(1);

const NAV_WIDTH: f32 = 188.0;
const ROW_TEXT: f32 = 13.0;

/// What the view tells the workspace.
pub(crate) enum SettingsEvent {
    /// The file was written with this text; apply it.
    Written(String),
}

/// The pages of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Section(Section),
    Appearance,
    Keyboard,
}

impl Page {
    const ALL: [Self; 6] = [
        Self::Section(Section::Editor),
        Self::Section(Section::Files),
        Self::Section(Section::Terminal),
        Self::Section(Section::Window),
        Self::Appearance,
        Self::Keyboard,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Section(section) => section.title(),
            Self::Appearance => "Appearance",
            Self::Keyboard => "Keyboard",
        }
    }
}

/// A row that opens something else instead of holding a value.
struct Link {
    page: Page,
    title: &'static str,
    description: &'static str,
    button: &'static str,
    action: fn() -> Box<dyn Action>,
    /// The current choice, shown beside the button.
    current: Option<fn(&App) -> Option<String>>,
}

const LINKS: &[Link] = &[
    Link {
        page: Page::Appearance,
        title: "Color Theme",
        description: "Colors of the window and the editor; each is previewed as you choose.",
        button: "Select Theme…",
        action: || Box::new(SelectTheme),
        current: Some(vireo_ui::active_theme_name),
    },
    Link {
        page: Page::Keyboard,
        title: "Keyboard Shortcuts",
        description: "See the keys of every command and add an entry to change one.",
        button: "Open Shortcuts",
        action: || Box::new(ShowKeybindings),
        current: None,
    },
    Link {
        page: Page::Keyboard,
        title: "Keyboard Shortcuts File",
        description: "Edit keybindings.json directly to rebind or free keys.",
        button: "Open File",
        action: || Box::new(OpenKeybindingsFile),
        current: None,
    },
];

/// One row of a page.
#[derive(Clone, Copy)]
enum Row {
    Setting(&'static SettingSpec),
    Link(&'static Link),
}

impl Row {
    fn matches(self, query: &str) -> bool {
        match self {
            Self::Setting(spec) => spec.matches(query),
            Self::Link(link) => matches_query(query, &[link.title, link.description, link.button]),
        }
    }
}

/// Rows listed together under one title.
struct Group {
    title: Option<&'static str>,
    rows: Vec<Row>,
}

impl Group {
    /// The groups of `page`.
    fn of(page: Page) -> Vec<Self> {
        match page {
            Page::Section(section) => groups(section)
                .into_iter()
                .map(|group| Self {
                    title: Some(group.title),
                    rows: group.settings.into_iter().map(Row::Setting).collect(),
                })
                .collect(),
            _ => vec![Self {
                title: None,
                rows: LINKS
                    .iter()
                    .filter(|link| link.page == page)
                    .map(Row::Link)
                    .collect(),
            }],
        }
    }
}

/// What to list: the groups of `page`, or with a search every matching row
/// of every page, one untitled group per page.
fn listing(page: Page, query: &str) -> Vec<(Page, Vec<Group>)> {
    if query.trim().is_empty() {
        return vec![(page, Group::of(page))];
    }
    Page::ALL
        .into_iter()
        .filter_map(|page| {
            let rows: Vec<Row> = Group::of(page)
                .into_iter()
                .flat_map(|group| group.rows)
                .filter(|row| row.matches(query))
                .collect();
            (!rows.is_empty()).then(|| (page, vec![Group { title: None, rows }]))
        })
        .collect()
}

/// One entry of a dropdown.
#[derive(Clone)]
struct Choice {
    value: &'static str,
    label: &'static str,
}

impl SearchableListItem for Choice {
    type Value = &'static str;

    fn title(&self) -> SharedString {
        self.label.into()
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

/// Why the controls cannot be used.
enum Notice {
    /// The file does not parse.
    Broken(String),
    /// An editor tab holds changes to the file that are not saved.
    Unsaved,
    /// Writing the file failed.
    WriteFailed(String),
}

impl Notice {
    /// Whether changes would be lost or refused.
    fn locks(&self) -> bool {
        !matches!(self, Self::WriteFailed(_))
    }
}

/// Parses `text` as a number of the range a setting accepts.
fn parse_number(text: &str, min: f64, max: f64, whole: bool) -> Result<f64, String> {
    let range = format!(
        "Enter {} from {} to {}.",
        if whole { "a whole number" } else { "a number" },
        format_number(min),
        format_number(max)
    );
    let number: f64 = text.trim().parse().map_err(|_| range.clone())?;
    if !number.is_finite() || !(min..=max).contains(&number) || (whole && number.fract() != 0.0) {
        return Err(range);
    }
    Ok(number)
}

/// A number as typed, without float noise: `14`, `1.4`.
fn format_number(number: f64) -> String {
    ((number * 100.0).round() / 100.0).to_string()
}

/// A number as it is written to the file.
#[expect(
    clippy::cast_possible_truncation,
    reason = "whole settings are small and range checked"
)]
fn number_value(number: f64, whole: bool) -> Value {
    if whole {
        Value::from(number.round() as i64)
    } else {
        Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

/// Whether a numeric setting holds whole numbers.
fn is_whole(spec: &SettingSpec) -> bool {
    default_of(spec.key).is_some_and(|default| !default.is_f64())
}

/// The settings tab.
pub(crate) struct SettingsView {
    document: Document,
    /// The file as last read or written; `None` while there is none.
    known: Option<String>,
    problem: Option<String>,
    write_failure: Option<String>,
    /// An editor tab holds unsaved changes to the file.
    json_unsaved: bool,
    page: Page,
    query: Entity<InputState>,
    inputs: HashMap<&'static str, Entity<InputState>>,
    selects: HashMap<&'static str, Entity<SelectState<Vec<Choice>>>>,
    /// Why what is typed in a field was not accepted, by key.
    errors: HashMap<&'static str, String>,
    /// Focus handles of the reset buttons' holders, by key.
    resets: HashMap<&'static str, FocusHandle>,
    /// Changes not yet written.
    write_pending: bool,
    write: Task<()>,
    focus_handle: FocusHandle,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SettingsEvent> for SettingsView {}

impl Focusable for SettingsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl SettingsView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let mut subscriptions = vec![cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })];
        let mut inputs = HashMap::new();
        let mut selects = HashMap::new();
        let mut resets = HashMap::new();
        for spec in CATALOGUE {
            resets.insert(spec.key, cx.focus_handle());
            match spec.kind {
                Kind::Text { .. } | Kind::Number { .. } => {
                    let placeholder = match spec.kind {
                        Kind::Text { placeholder } => placeholder,
                        _ => "",
                    };
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, event: &InputEvent, window, cx| {
                            this.input_event(spec, input, event, window, cx);
                        },
                    ));
                    subscriptions.push(cx.subscribe_in(
                        &input,
                        window,
                        move |this, input, event: &NumberInputEvent, window, cx| {
                            let NumberInputEvent::Step(action) = event;
                            this.step(spec, *action, input, window, cx);
                        },
                    ));
                    inputs.insert(spec.key, input);
                }
                Kind::Enum(choices) => {
                    let items = choices
                        .iter()
                        .map(|&(value, label)| Choice { value, label })
                        .collect::<Vec<_>>();
                    let select = cx.new(|cx| SelectState::new(items, None, window, cx));
                    subscriptions.push(cx.subscribe_in(
                        &select,
                        window,
                        move |this, _, event: &SelectEvent<Vec<Choice>>, window, cx| {
                            let SelectEvent::Confirm(Some(value)) = event else {
                                return;
                            };
                            this.commit(spec, Value::String((*value).to_owned()), true, window, cx);
                        },
                    ));
                    selects.insert(spec.key, select);
                }
                Kind::Bool => {}
            }
        }
        let poll = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;
                if this.update_in(cx, SettingsView::poll).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            document: Document::default(),
            known: None,
            problem: None,
            write_failure: None,
            json_unsaved: false,
            page: Page::Section(Section::Editor),
            query,
            inputs,
            selects,
            errors: HashMap::new(),
            resets,
            write_pending: false,
            write: Task::ready(()),
            focus_handle: cx.focus_handle(),
            _poll: poll,
            _subscriptions: subscriptions,
        };
        this.load(read_file(), window, cx);
        this
    }

    /// Moves the cursor into the search field.
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.query.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Tells whether an editor tab holds unsaved changes to the file; they
    /// would be overwritten, so the controls wait.
    pub(crate) fn set_json_unsaved(&mut self, unsaved: bool, cx: &mut Context<Self>) {
        if self.json_unsaved != unsaved {
            self.json_unsaved = unsaved;
            cx.notify();
        }
    }

    /// Reads the file again, as after it was saved from an editor.
    pub(crate) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load(read_file(), window, cx);
    }

    /// Writes changes still waiting for their pause to end; returns the
    /// text written, if any.
    pub(crate) fn flush(&mut self, cx: &mut Context<Self>) -> Option<String> {
        if !std::mem::take(&mut self.write_pending) {
            return None;
        }
        self.write = Task::ready(());
        let path = settings_path()?;
        let text = self.document.to_text();
        let unchanged = match &self.known {
            Some(known) => *known == text,
            None => self.document == Document::default(),
        };
        if unchanged {
            return None;
        }
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, &text));
        let written = match result {
            Ok(()) => {
                self.write_failure = None;
                self.known = Some(text.clone());
                cx.emit(SettingsEvent::Written(text.clone()));
                Some(text)
            }
            Err(err) => {
                self.write_failure = Some(err.to_string());
                None
            }
        };
        cx.notify();
        written
    }

    /// Picks up changes other programs made to the file.
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = read_file();
        if text != self.known && !self.write_pending {
            self.load(text, window, cx);
        }
    }

    fn load(&mut self, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        match Document::parse(text.as_deref().unwrap_or_default()) {
            Ok(document) => {
                self.document = document;
                self.problem = None;
            }
            Err(err) => self.problem = Some(err),
        }
        self.known = text;
        self.errors.clear();
        self.sync_controls(window, cx);
        cx.notify();
    }

    fn notice(&self) -> Option<Notice> {
        if let Some(problem) = &self.problem {
            return Some(Notice::Broken(problem.clone()));
        }
        if self.json_unsaved {
            return Some(Notice::Unsaved);
        }
        self.write_failure.clone().map(Notice::WriteFailed)
    }

    /// Shows the file's values in the fields and dropdowns.
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for spec in CATALOGUE {
            let value = self.document.value(spec);
            if let Some(input) = self.inputs.get(spec.key) {
                let text = match &value {
                    Value::String(text) => text.clone(),
                    Value::Number(number) => format_number(number.as_f64().unwrap_or_default()),
                    _ => String::new(),
                };
                input.update(cx, |state, cx| {
                    if state.value() != text.as_str() {
                        state.set_value(text, window, cx);
                    }
                });
            }
            if let (Some(select), Kind::Enum(choices), Some(name)) =
                (self.selects.get(spec.key), spec.kind, value.as_str())
                && let Some(&(chosen, _)) = choices.iter().find(|(choice, _)| *choice == name)
            {
                select.update(cx, |state, cx| {
                    state.set_selected_value(&chosen, window, cx);
                });
            }
        }
    }

    // --- Changing values ---------------------------------------------------

    /// Sets `spec` in the document and writes it, now or after a pause.
    fn commit(
        &mut self,
        spec: &'static SettingSpec,
        value: Value,
        now: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.notice().is_some_and(|notice| notice.locks()) {
            return;
        }
        self.document.set(spec, value);
        self.write_pending = true;
        if now {
            self.flush(cx);
        } else {
            self.write = cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(WRITE_DELAY).await;
                let _ = this.update(cx, SettingsView::flush);
            });
        }
        cx.notify();
    }

    fn input_event(
        &mut self,
        spec: &'static SettingSpec,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => self.typed(spec, input, window, cx),
            InputEvent::PressEnter { .. } => {
                self.flush(cx);
            }
            InputEvent::Blur => {
                self.flush(cx);
                // What was typed was not accepted; show what is in effect.
                if self.errors.remove(spec.key).is_some() {
                    self.sync_controls(window, cx);
                    cx.notify();
                }
            }
            InputEvent::Focus => {}
        }
    }

    fn typed(
        &mut self,
        spec: &'static SettingSpec,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = input.read(cx).value();
        match spec.kind {
            Kind::Number { min, max, .. } => {
                let whole = is_whole(spec);
                match parse_number(&text, min, max, whole) {
                    Ok(number) => {
                        self.errors.remove(spec.key);
                        self.commit(spec, number_value(number, whole), false, window, cx);
                    }
                    Err(message) => {
                        self.errors.insert(spec.key, message);
                        cx.notify();
                    }
                }
            }
            _ => self.commit(
                spec,
                Value::String(text.trim().to_owned()),
                false,
                window,
                cx,
            ),
        }
    }

    /// The stepper buttons and arrow keys of a number field.
    fn step(
        &mut self,
        spec: &'static SettingSpec,
        action: StepAction,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Kind::Number { min, max, step } = spec.kind else {
            return;
        };
        let whole = is_whole(spec);
        let current = parse_number(&input.read(cx).value(), min, max, whole)
            .ok()
            .or_else(|| self.document.value(spec).as_f64())
            .unwrap_or(min);
        let next = match action {
            StepAction::Increment => current + step,
            StepAction::Decrement => current - step,
        };
        let next = (next.clamp(min, max) * 100.0).round() / 100.0;
        self.errors.remove(spec.key);
        input.update(cx, |state, cx| {
            state.set_value(format_number(next), window, cx);
        });
        self.commit(spec, number_value(next, whole), false, window, cx);
    }

    fn reset(&mut self, spec: &'static SettingSpec, window: &mut Window, cx: &mut Context<Self>) {
        if self.notice().is_some_and(|notice| notice.locks()) {
            return;
        }
        self.document.reset(spec);
        self.errors.remove(spec.key);
        self.write_pending = true;
        self.flush(cx);
        self.sync_controls(window, cx);
        cx.notify();
    }

    fn select_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.query
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    // --- Rendering ---------------------------------------------------------

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let buttons = Page::ALL.into_iter().enumerate().map(|(index, page)| {
            let selected = page == self.page;
            let hover = theme.list_hover;
            div()
                .id(("settings-page", index))
                .w_full()
                .h(px(28.0))
                .px_2()
                .flex()
                .items_center()
                .rounded(px(4.0))
                .text_size(px(13.0))
                .cursor_pointer()
                .when(selected, |el| {
                    el.bg(theme.list_active).text_color(theme.foreground)
                })
                .when(!selected, |el| {
                    el.text_color(theme.muted_foreground)
                        .hover(move |style| style.bg(hover))
                })
                .child(page.title())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_page(page, window, cx);
                }))
        });
        v_flex()
            .flex_none()
            .w(px(NAV_WIDTH))
            .h_full()
            .p_2()
            .gap_0p5()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .children(buttons)
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let border = cx.theme().border;
        h_flex()
            .flex_none()
            .h(px(48.0))
            .px_4()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .child(
                div().flex_1().max_w(px(520.0)).child(
                    Input::new(&self.query)
                        .small()
                        .prefix(Icon::new(Lucide::Search).small())
                        .cleanable(true),
                ),
            )
            .child(div().flex_1())
            .child(
                Button::new("settings-open-json")
                    .ghost()
                    .small()
                    .icon(Icon::new(Lucide::Braces))
                    .tooltip("Open Settings (JSON)")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(OpenSettingsJson), cx);
                    }),
            )
    }

    fn render_notice(notice: &Notice, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (message, button) = match notice {
            Notice::Broken(err) => (
                format!("settings.json has a mistake, so it is left as it is. {err}"),
                "Open settings.json",
            ),
            Notice::Unsaved => (
                "settings.json has unsaved changes in an editor tab. Save or close it to edit settings here."
                    .to_owned(),
                "Show settings.json",
            ),
            Notice::WriteFailed(err) => (
                format!("settings.json could not be written. {err}"),
                "Open settings.json",
            ),
        };
        h_flex()
            .flex_none()
            .mx_4()
            .mt_3()
            .px_3()
            .py_2()
            .gap_3()
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(theme.warning.opacity(0.5))
            .bg(theme.warning.opacity(0.12))
            .text_size(px(12.5))
            .child(
                Icon::new(Lucide::TriangleAlert)
                    .small()
                    .text_color(theme.warning),
            )
            .child(div().flex_1().min_w_0().child(message))
            .child(
                Button::new("settings-notice")
                    .small()
                    .label(button)
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(OpenSettingsJson), cx);
                    }),
            )
    }

    fn render_rows(
        &mut self,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.query.read(cx).value().to_string();
        let searching = !query.trim().is_empty();
        let listed = listing(self.page, &query);
        let theme = cx.theme().clone();
        let mut content = v_flex().w_full().max_w(px(780.0)).py_2();
        if listed.is_empty() {
            content = content.child(
                div()
                    .px_4()
                    .py_6()
                    .text_size(px(ROW_TEXT))
                    .text_color(theme.muted_foreground)
                    .child("No settings match your search."),
            );
        }
        for (page, groups) in listed {
            if searching {
                content = content.child(
                    div()
                        .px_4()
                        .pt_4()
                        .pb_1()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(page.title().to_uppercase()),
                );
            }
            for group in groups {
                if let Some(title) = group.title {
                    content = content.child(
                        div()
                            .px_4()
                            .pt_4()
                            .pb_1()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    );
                }
                for row in group.rows {
                    content = content.child(match row {
                        Row::Setting(spec) => self.render_setting(spec, locked, window, cx),
                        Row::Link(link) => Self::render_link(link, &theme, cx),
                    });
                }
            }
        }
        div()
            .id("settings-rows")
            .flex_1()
            .min_h_0()
            .child(content)
            .overflow_y_scrollbar()
            .into_any_element()
    }

    fn render_setting(
        &mut self,
        spec: &'static SettingSpec,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let value = self.document.value(spec);
        let control = self.render_control(spec, &value, locked, window, cx);
        let modified = self.document.is_modified(spec);
        let reset = modified.then(|| {
            let holder = self.resets.get(spec.key).cloned();
            div()
                .when_some(holder, |el, handle| el.track_focus(&handle))
                .invisible()
                .group_hover(spec.key, Styled::visible)
                .in_focus(Styled::visible)
                .child(
                    Button::new(SharedString::from(format!("reset-{}", spec.key)))
                        .ghost()
                        .xsmall()
                        .icon(Icon::new(Lucide::RotateCcw))
                        .tooltip("Reset to Default")
                        .disabled(locked)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.reset(spec, window, cx);
                        })),
                )
        });
        let error = self.errors.get(spec.key).cloned();
        row_frame(
            spec.key,
            spec.title,
            Some(spec.key),
            spec.description,
            modified,
            error,
            control,
            reset,
            &theme,
        )
    }

    fn render_control(
        &self,
        spec: &'static SettingSpec,
        value: &Value,
        locked: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match spec.kind {
            Kind::Bool => Switch::new(spec.key)
                .small()
                .checked(value.as_bool().unwrap_or_default())
                .disabled(locked)
                .accessibility_label(spec.title)
                .on_change(cx.listener(move |this, checked: &bool, window, cx| {
                    this.commit(spec, Value::Bool(*checked), true, window, cx);
                }))
                .into_any_element(),
            Kind::Number { .. } => self.inputs.get(spec.key).map_or_else(
                || div().into_any_element(),
                |input| {
                    div()
                        .w(px(132.0))
                        .child(
                            NumberInput::new(input)
                                .small()
                                .disabled(locked)
                                .accessibility_label(spec.title),
                        )
                        .into_any_element()
                },
            ),
            Kind::Text { .. } => self.inputs.get(spec.key).map_or_else(
                || div().into_any_element(),
                |input| {
                    div()
                        .w(px(220.0))
                        .child(Input::new(input).small().disabled(locked))
                        .into_any_element()
                },
            ),
            Kind::Enum(_) => self.selects.get(spec.key).map_or_else(
                || div().into_any_element(),
                |select| {
                    div()
                        .w(px(180.0))
                        .child(
                            Select::new(select)
                                .small()
                                .disabled(locked)
                                .accessibility_label(spec.title),
                        )
                        .into_any_element()
                },
            ),
        }
    }

    fn render_link(link: &'static Link, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let current = link.current.and_then(|current| current(cx));
        let action = link.action;
        let control = h_flex()
            .gap_3()
            .items_center()
            .when_some(current, |el, name| {
                el.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.muted_foreground)
                        .child(name),
                )
            })
            .child(Button::new(link.title).small().label(link.button).on_click(
                move |_, window, cx| {
                    window.dispatch_action(action(), cx);
                },
            ))
            .into_any_element();
        row_frame(
            link.title,
            link.title,
            None,
            link.description,
            false,
            None,
            control,
            None::<AnyElement>,
            theme,
        )
    }
}

/// The layout every row shares: title, key and description on the left,
/// the control on the right, and a bar at the edge when the value is not
/// the default.
#[expect(
    clippy::too_many_arguments,
    reason = "the parts of one row, built by two callers"
)]
fn row_frame(
    id: &'static str,
    title: &'static str,
    key: Option<&'static str>,
    description: &'static str,
    modified: bool,
    error: Option<String>,
    control: AnyElement,
    reset: Option<impl IntoElement>,
    theme: &Theme,
) -> AnyElement {
    let hover = theme.list_hover.opacity(0.5);
    h_flex()
        .id(ElementId::from(id))
        .group(id)
        .relative()
        .items_start()
        .gap_4()
        .px_4()
        .py_2p5()
        .text_size(px(ROW_TEXT))
        .hover(move |style| style.bg(hover))
        .when(modified, |el| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(8.0))
                    .bottom(px(8.0))
                    .w(px(2.0))
                    .rounded_full()
                    .bg(theme.primary),
            )
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    h_flex()
                        .gap_2()
                        .items_baseline()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(title),
                        )
                        .when_some(key, |el, key| {
                            el.child(
                                div()
                                    .text_size(px(11.5))
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(key),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme.muted_foreground)
                        .child(description),
                )
                .when_some(error, |el, error| {
                    el.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(theme.danger)
                            .child(error),
                    )
                }),
        )
        .child(
            h_flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(control)
                .child(div().flex_none().w(px(24.0)).children(reset)),
        )
        .into_any_element()
}

/// The settings file's text, when there is a file.
fn read_file() -> Option<String> {
    settings_path().and_then(|path| std::fs::read_to_string(path).ok())
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let notice = self.notice();
        let locked = notice.as_ref().is_some_and(Notice::locks);
        let background = vireo_ui::color(cx.vireo_theme().colors.editor_background);
        let nav = self.render_nav(cx);
        let header = self.render_header(cx);
        let banner = notice.map(|notice| Self::render_notice(&notice, cx));
        let rows = self.render_rows(locked, window, cx);
        h_flex()
            .id("settings-view")
            .key_context("SettingsView")
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(background)
            .child(nav)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(header)
                    .children(banner)
                    .child(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(groups: &[Group]) -> Vec<&'static str> {
        groups
            .iter()
            .flat_map(|group| &group.rows)
            .map(|row| match row {
                Row::Setting(spec) => spec.key,
                Row::Link(link) => link.title,
            })
            .collect()
    }

    #[test]
    fn a_page_lists_its_own_rows() {
        let listed = listing(Page::Section(Section::Files), "");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            keys(&listed[0].1),
            [
                "files.auto_save",
                "files.trim_trailing_whitespace",
                "files.insert_final_newline",
                "files.format_on_save"
            ]
        );
        let keyboard = listing(Page::Keyboard, "   ");
        assert_eq!(
            keys(&keyboard[0].1),
            ["Keyboard Shortcuts", "Keyboard Shortcuts File"]
        );
    }

    #[test]
    fn a_page_lists_titled_groups_and_a_search_does_not() {
        let editor = listing(Page::Section(Section::Editor), "");
        let titles: Vec<_> = editor[0].1.iter().map(|group| group.title).collect();
        assert_eq!(titles.first(), Some(&Some("Font")));
        assert!(titles.iter().all(Option::is_some));
        let keyboard = listing(Page::Keyboard, "");
        assert_eq!(keyboard[0].1.len(), 1);
        assert_eq!(keyboard[0].1[0].title, None);

        let found = listing(Page::Section(Section::Editor), "cursor");
        assert!(found.iter().all(|(_, groups)| groups.len() == 1));
        assert!(found.iter().all(|(_, groups)| groups[0].title.is_none()));
    }

    #[test]
    fn a_search_spans_every_page_and_drops_empty_ones() {
        let listed = listing(Page::Section(Section::Window), "wrap");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, Page::Section(Section::Editor));
        assert_eq!(keys(&listed[0].1), ["editor.word_wrap"]);

        let listed = listing(Page::Section(Section::Window), "color theme");
        assert_eq!(listed.len(), 1);
        assert_eq!(keys(&listed[0].1), ["Color Theme"]);

        let listed = listing(Page::Section(Section::Window), "save");
        let pages: Vec<_> = listed.iter().map(|(page, _)| *page).collect();
        assert!(pages.contains(&Page::Section(Section::Files)));
        assert!(listing(Page::Appearance, "no such setting").is_empty());
    }

    #[test]
    fn numbers_are_checked_against_their_range() {
        assert_eq!(parse_number(" 12 ", 1.0, 16.0, true), Ok(12.0));
        assert_eq!(parse_number("1.4", 0.0, 4.0, false), Ok(1.4));
        assert!(parse_number("0", 1.0, 16.0, true).is_err());
        assert!(parse_number("17", 1.0, 16.0, true).is_err());
        assert!(parse_number("2.5", 1.0, 16.0, true).is_err());
        assert!(parse_number("", 1.0, 16.0, true).is_err());
        assert!(parse_number("abc", 1.0, 16.0, true).is_err());
        assert!(parse_number("NaN", 0.0, 4.0, false).is_err());
        let message = parse_number("99", 1.0, 16.0, true).expect_err("out of range");
        assert_eq!(message, "Enter a whole number from 1 to 16.");
    }

    #[test]
    fn numbers_show_without_float_noise() {
        assert_eq!(format_number(14.0), "14");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.4), "1.4");
    }

    #[test]
    fn whole_settings_are_the_ones_with_whole_defaults() {
        let tab_size = CATALOGUE.iter().find(|spec| spec.key == "editor.tab_size");
        let font_size = CATALOGUE.iter().find(|spec| spec.key == "editor.font_size");
        assert!(tab_size.is_some_and(is_whole));
        assert!(font_size.is_some_and(|spec| !is_whole(spec)));
        assert_eq!(number_value(4.0, true), serde_json::json!(4));
        assert_eq!(number_value(1.4, false), serde_json::json!(1.4));
    }
}
