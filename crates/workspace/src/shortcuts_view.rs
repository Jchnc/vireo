//! The shortcuts tab: every command with the keys it runs on, searched by
//! name or by pressing keys, sorted into categories, with conflicts marked,
//! and edited by pressing the keys wanted.
//!
//! The tab never writes a file. It tells the workspace which
//! [`Change`](crate::keymap::Change)s to make to the key bindings file and
//! is handed the rows again once the key map has been reloaded, which is
//! what the user's file looks like to the rest of the application too.

mod capture;
mod rail;
mod rows;
mod sheet;

use std::collections::HashMap;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton, SearchField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListState,
    ParentElement as _, Render, ScrollHandle, Styled, Subscription, Window, div, px,
};
use vireo_ui::zoom::zoomed;

use crate::keymap::Change;
use crate::settings_view::CONTENT_WIDTH;
use crate::shortcuts::{self, Category, Recording, Row, Typed};
use capture::Capture;
use rows::Item;

/// How far past the edge of the view the list lays out lines, so that scrolling does not show
/// them being made.
const OVERDRAW: f32 = 600.0;

/// What the tab asks of the workspace.
pub(crate) enum ShortcutsEvent {
    /// Make these changes to the key bindings file, then give the tab its
    /// rows again.
    Change(Vec<Change>),
    /// Open the key bindings file in an editor.
    OpenFile,
    /// Save this Markdown document where the user chooses.
    Export(String),
    /// What the search field says changed, which is part of where the user is.
    Moved,
}

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Category(Category),
    /// Commands whose keys the user's file changes.
    Changed,
    /// Commands that share keys with another.
    Conflicts,
}

/// The two pages of the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    List,
    /// The cheat sheet: what has keys, the most used first.
    Sheet,
}

/// The shortcuts tab.
pub(crate) struct ShortcutsView {
    rows: Vec<Row>,
    /// For the bindings several commands share, the rows they share with.
    conflicts: HashMap<(usize, usize), Vec<usize>>,
    page: Page,
    filter: Filter,
    query: Entity<InputState>,
    /// Looking for what some keys do: the keys typed so far.
    finding: Option<Recording>,
    /// The command whose row is selected.
    selected: Option<String>,
    capture: Option<Capture>,
    /// The scroll of the cheat sheet.
    scroll: ScrollHandle,
    /// What the list is made of, and how tall each of its lines was.
    list: ListState,
    items: Vec<Item>,
    /// How many commands the list shows.
    shown: usize,
    /// The zoom the lines were measured at.
    zoom: f32,
    focus_handle: FocusHandle,
    /// Reads keys before the key map does, while keys are being recorded.
    interceptor: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ShortcutsEvent> for ShortcutsView {}

impl Focusable for ShortcutsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ShortcutsView {
    pub(crate) fn new(rows: Vec<Row>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search by command, category or keys")
        });
        let search = cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.emit(ShortcutsEvent::Moved);
                cx.notify();
            }
        });
        let conflicts = shortcuts::conflicts(&rows);
        Self {
            rows,
            conflicts,
            page: Page::List,
            filter: Filter::All,
            query,
            finding: None,
            selected: None,
            capture: None,
            scroll: ScrollHandle::new(),
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            items: Vec::new(),
            shown: 0,
            zoom: vireo_ui::zoom::factor(),
            focus_handle: cx.focus_handle(),
            interceptor: None,
            _subscriptions: vec![search],
        }
    }

    /// Shows `rows`, after the key map changed.
    pub(crate) fn set_rows(&mut self, rows: Vec<Row>, cx: &mut Context<Self>) {
        self.conflicts = shortcuts::conflicts(&rows);
        self.rows = rows;
        // The keys of a row may take another height.
        self.list.remeasure();
        cx.notify();
    }

    /// What was typed in the search field: where the user is in the tab.
    pub(crate) fn search(&self, cx: &App) -> String {
        self.query.read(cx).value().to_string()
    }

    /// Shows the list searched for `search`, as the user left it.
    pub(crate) fn show_search(
        &mut self,
        search: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query
            .update(cx, |state, cx| state.set_value(search, window, cx));
        cx.notify();
    }

    /// Moves the cursor into the search field.
    pub(crate) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.update(cx, |state, cx| state.focus(window, cx));
    }

    /// The row of a command.
    fn row_of(&self, command: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.command == command)
    }

    fn has_conflict(&self, index: usize) -> bool {
        self.rows[index]
            .bindings
            .iter()
            .enumerate()
            .any(|(binding, _)| self.conflicts.contains_key(&(index, binding)))
    }

    /// Whether the filter lets the row through.
    fn in_filter(&self, index: usize) -> bool {
        let row = &self.rows[index];
        match self.filter {
            Filter::All => true,
            Filter::Category(category) => row.category == category,
            Filter::Changed => row.changed,
            Filter::Conflicts => self.has_conflict(index),
        }
    }

    /// The rows shown: those of the filter that match the search, or that
    /// run on the keys being looked for.
    fn visible(&self, cx: &App) -> Vec<usize> {
        let query = self.query.read(cx).value().to_string();
        let keys = self.finding.as_ref().and_then(Recording::keys);
        (0..self.rows.len())
            .filter(|&index| self.in_filter(index))
            .filter(|&index| match &keys {
                Some(keys) => self.rows[index].runs_on(keys),
                None => self.finding.is_some() || self.rows[index].matches(&query),
            })
            .collect()
    }

    // --- Actions -----------------------------------------------------------

    fn select_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.page = Page::List;
        cx.notify();
    }

    fn select_row(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(command.to_owned());
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn ask(changes: Vec<Change>, cx: &mut Context<Self>) {
        cx.emit(ShortcutsEvent::Change(changes));
    }

    /// Takes the keys of a binding from its command.
    fn remove(&mut self, row: usize, binding: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(row) else {
            return;
        };
        let Some(binding) = row.bindings.get(binding) else {
            return;
        };
        let change = Change::Unbind {
            command: row.command.clone(),
            keys: binding.keys.clone(),
            context: binding.context.clone(),
            user: binding.source == shortcuts::Source::User,
        };
        Self::ask(vec![change], cx);
    }

    /// Gives a command the keys it has by default again.
    fn reset(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(row) {
            let command = row.command.clone();
            Self::ask(vec![Change::Reset { command }], cx);
        }
    }

    fn move_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let visible = self.visible(cx);
        let current = self
            .selected
            .as_deref()
            .and_then(|command| self.row_of(command))
            .and_then(|row| visible.iter().position(|&shown| shown == row));
        let next = match (current, forward) {
            (None, _) => 0,
            (Some(at), true) => (at + 1).min(visible.len().saturating_sub(1)),
            (Some(at), false) => at.saturating_sub(1),
        };
        let Some(&row) = visible.get(next) else {
            return;
        };
        let command = self.rows[row].command.clone();
        let line = self
            .items
            .iter()
            .position(|item| matches!(item, Item::Row { index, .. } if *index == row));
        if let Some(line) = line {
            self.list.scroll_to_reveal_item(line);
        }
        self.selected = Some(command);
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.capture.is_some() || self.finding.is_some() || self.page != Page::List {
            return;
        }
        let selected = self
            .selected
            .as_deref()
            .and_then(|command| self.row_of(command));
        match (event.keystroke.key.as_str(), selected) {
            ("down", _) => self.move_selection(true, cx),
            ("up", _) => self.move_selection(false, cx),
            ("enter", Some(row)) => self.edit(row, None, window, cx),
            ("delete", Some(row)) if !self.rows[row].bindings.is_empty() => {
                self.remove(row, 0, cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // --- Finding by keys ---------------------------------------------------

    /// Starts or stops looking for what a chord does.
    fn toggle_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding.take().is_some() {
            self.disarm();
            self.query
                .update(cx, |state, cx| state.set_value("", window, cx));
        } else {
            self.finding = Some(Recording::default());
            self.query
                .update(cx, |state, cx| state.set_value("", window, cx));
            window.focus(&self.focus_handle, cx);
            self.arm(window, cx);
        }
        cx.notify();
    }

    fn show_finding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label = self.finding.as_ref().map(Recording::label);
        if let Some(label) = label {
            self.query
                .update(cx, |state, cx| state.set_value(label, window, cx));
        }
    }

    // --- Reading keys ------------------------------------------------------

    /// Starts taking every key pressed in this window for the recording,
    /// before it can run a command.
    fn arm(&mut self, window: &Window, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        let target = window.window_handle();
        self.interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != target {
                return;
            }
            cx.stop_propagation();
            let keystroke = event.keystroke.clone();
            this.update(cx, |view, cx| view.typed(&keystroke, window, cx))
                .ok();
        }));
    }

    /// Lets keys reach the commands again.
    fn disarm(&mut self) {
        self.interceptor = None;
    }

    /// A key was pressed while recording.
    fn typed(
        &mut self,
        keystroke: &vireo_ui::gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(capture) = &mut self.capture {
            let typed = capture.recording.interpret(keystroke);
            match typed {
                Typed::Cancel => self.close_capture(window, cx),
                Typed::Confirm => self.commit_capture(window, cx),
                other => capture.recording.apply(&other),
            }
        } else if let Some(finding) = &mut self.finding {
            let typed = finding.interpret(keystroke);
            match typed {
                Typed::Cancel | Typed::Confirm => {
                    // Stop reading; the rows stay filtered by what was typed.
                    self.disarm();
                    if typed == Typed::Cancel {
                        self.finding = None;
                        self.query
                            .update(cx, |state, cx| state.set_value("", window, cx));
                    }
                }
                other => {
                    finding.apply(&other);
                    self.show_finding(window, cx);
                }
            }
        }
        cx.notify();
    }
}

impl Render for ShortcutsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = vireo_ui::color(cx.vireo_theme().colors.editor_background);
        let body = match self.page {
            Page::List => self.render_list(window, cx),
            Page::Sheet => self.render_sheet(cx),
        };
        let capture = self.render_capture(cx);
        div()
            .id("shortcuts-view")
            .key_context("ShortcutsView")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::key_down))
            .relative()
            .size_full()
            .bg(background)
            .child(
                h_flex().size_full().child(self.render_rail(cx)).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.render_header(cx))
                        .child(body),
                ),
            )
            .children(capture)
    }
}

impl ShortcutsView {
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let finding = self.finding.is_some();
        let record = IconButton::new("shortcuts-record", Lucide::Keyboard)
            .inside(FieldSize::Large)
            .toggled(finding)
            .tooltip(if finding {
                "Stop recording keys"
            } else {
                "Record keys: press a chord to see what it does"
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_finding(window, cx)));
        let sheet = self.page == Page::Sheet;
        let search = SearchField::new("shortcuts-search", &self.query)
            .size(FieldSize::Large)
            .flex_1()
            .text_size(zoomed(13.0))
            .toggle(record);
        h_flex()
            .flex_none()
            .h(zoomed(56.0))
            .px_6()
            .justify_center()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .w_full()
                    .max_w(zoomed(CONTENT_WIDTH - 48.0))
                    .gap_3()
                    .items_center()
                    .when(!sheet, |el| el.child(search))
                    .when(sheet, |el| el.child(div().flex_1()))
                    .child(
                        Button::new(
                            "shortcuts-page",
                            if sheet { "Back to list" } else { "Cheat sheet" },
                        )
                        .kind(ButtonKind::Ghost)
                        .size(FieldSize::Large)
                        .icon(if sheet {
                            Lucide::List
                        } else {
                            Lucide::BookOpenText
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.page = if sheet { Page::List } else { Page::Sheet };
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new("shortcuts-export", "Export")
                            .kind(ButtonKind::Ghost)
                            .size(FieldSize::Large)
                            .icon(Lucide::FileDown)
                            .tooltip("Export the shortcuts as a Markdown document")
                            .on_click(cx.listener(|this, _, _, cx| {
                                let text = shortcuts::markdown(&this.rows);
                                cx.emit(ShortcutsEvent::Export(text));
                            })),
                    )
                    .child(
                        Button::new("shortcuts-open-json", "Open JSON")
                            .kind(ButtonKind::Ghost)
                            .size(FieldSize::Large)
                            .icon(Lucide::Braces)
                            .tooltip("Open keybindings.json")
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(ShortcutsEvent::OpenFile);
                            })),
                    ),
            )
    }

    /// The list page: a title, the search state, and the rows by category.
    fn render_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.render_rows(window, cx)
    }
}
