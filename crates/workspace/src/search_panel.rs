//! Project-wide text search panel.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use vireo_search::{
    FileMatches, LineMatch, Replacement, SearchError, SearchOptions, SearchQuery, SearchSummary,
};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{Input, InputEvent, InputState};
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, Sizable as _, Size, Theme, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, UniformListScrollHandle, Window,
    actions, div, px, uniform_list,
};

mod replace;

use replace::{ROW_GROUP, hover_overlay, row_button};
pub(crate) use replace::{ReplaceReport, ReplaceRequest, ReplaceScope, describe};

const KEY_CONTEXT: &str = "SearchPanel";
const DEBOUNCE: Duration = Duration::from_millis(150);
// How often results found on the worker thread are pulled into the view.
const POLL: Duration = Duration::from_millis(40);
const ROW_HEIGHT: f32 = 22.0;
const TEXT_SIZE: f32 = 12.5;
// Context kept before the first match when a line is cut for display.
const LEAD_CONTEXT: usize = 24;
const ELLIPSIS: &str = "\u{2026}";

actions!(
    search_panel,
    [
        ToggleCaseSensitive,
        ToggleWholeWord,
        ToggleRegex,
        ReplaceAll
    ]
);

/// Registers the search option shortcuts. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("alt-c", ToggleCaseSensitive, context),
        KeyBinding::new("alt-w", ToggleWholeWord, context),
        KeyBinding::new("alt-r", ToggleRegex, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-alt-enter"
            } else {
                "ctrl-alt-enter"
            },
            ReplaceAll,
            context,
        ),
    ]);
}

pub(crate) enum SearchPanelEvent {
    /// Open `path` and select `range` on 0-based `line`; `range` is byte
    /// offsets within the full line.
    Open {
        path: PathBuf,
        line: u32,
        range: Range<usize>,
    },
    /// Replace in the files of a request; answer with
    /// [`SearchPanel::finish_replace`].
    Replace(ReplaceRequest),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Toggle {
    CaseSensitive,
    WholeWord,
    Regex,
}

#[derive(Clone, Copy, Default)]
struct Options {
    case_sensitive: bool,
    whole_word: bool,
    regex: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Idle,
    Searching,
    Done { truncated: bool },
    Failed(SharedString),
}

enum Message {
    File(FileMatches),
    Done(Result<SearchSummary, SearchError>),
}

// A search in flight. Dropping the poll task detaches the view from the
// worker, and `cancel` makes the worker stop walking.
struct Run {
    cancel: Arc<AtomicBool>,
    _poll: Task<()>,
}

struct FileGroup {
    path: PathBuf,
    relative: String,
    name: SharedString,
    directory: SharedString,
    lines: Vec<LineHit>,
    collapsed: bool,
}

struct LineHit {
    line: u32,
    // The line as the search delivered it, which replacing matches against.
    found: LineMatch,
    // Trimmed for display; `ranges` index into it.
    text: SharedString,
    ranges: Vec<Range<usize>>,
    // First match within the full line, as `Open` reports it.
    open: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    File(usize),
    Line { file: usize, line: usize },
}

pub(crate) struct SearchPanel {
    root: Option<PathBuf>,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    show_replace: bool,
    options: Options,
    // The query that found the current results.
    searched: Option<SearchQuery>,
    // That query with the replacement typed, while there is text to preview.
    replacer: Option<Replacement>,
    // A replacement the workspace is carrying out.
    replacing: bool,
    files: Vec<FileGroup>,
    matches: usize,
    rows: Vec<Row>,
    status: Status,
    selected: Option<(PathBuf, u32)>,
    scroll: UniformListScrollHandle,
    debounce: Option<Task<()>>,
    run: Option<Run>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<SearchPanelEvent> for SearchPanel {}

impl SearchPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("Replace"));
        let query_events = cx.subscribe_in(&query, window, |this, _, event, _, cx| match event {
            InputEvent::Change => this.schedule(false, cx),
            InputEvent::PressEnter { .. } => this.schedule(true, cx),
            _ => {}
        });
        let replacement_events = cx.subscribe_in(&replacement, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.refresh_replacer(cx);
            }
        });
        Self {
            root: None,
            query,
            replacement,
            show_replace: false,
            options: Options::default(),
            searched: None,
            replacer: None,
            replacing: false,
            files: Vec::new(),
            matches: 0,
            rows: Vec::new(),
            status: Status::Idle,
            selected: None,
            scroll: UniformListScrollHandle::new(),
            debounce: None,
            run: None,
            _subscriptions: [query_events, replacement_events],
        }
    }

    /// Sets the folder to search, or `None` when no folder is open. Results
    /// of the previous folder are dropped.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.debounce = None;
        self.stop();
        self.clear();
        cx.notify();
    }

    pub(crate) fn focus_query(
        &self,
        select_all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.query.update(cx, |state, cx| {
            state.focus(window, cx);
            if select_all {
                state.select_all(window, cx);
            }
        });
    }

    /// Replaces the query with the first line of `text` and searches at once.
    pub(crate) fn set_query(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let line = text.lines().next().unwrap_or_default().to_owned();
        self.query
            .update(cx, |state, cx| state.set_value(line, window, cx));
        self.schedule(true, cx);
    }

    // --- Searching -------------------------------------------------------

    fn toggle(&mut self, toggle: Toggle, cx: &mut Context<Self>) {
        let flag = match toggle {
            Toggle::CaseSensitive => &mut self.options.case_sensitive,
            Toggle::WholeWord => &mut self.options.whole_word,
            Toggle::Regex => &mut self.options.regex,
        };
        *flag = !*flag;
        self.schedule(true, cx);
    }

    // Replaces whatever search is pending or running with one for the
    // current query: right away, or after the typing pause.
    fn schedule(&mut self, immediate: bool, cx: &mut Context<Self>) {
        self.debounce = None;
        self.stop();
        if self.query.read(cx).value().is_empty() {
            self.clear();
            cx.notify();
        } else if immediate {
            self.start(cx);
        } else {
            self.debounce = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DEBOUNCE).await;
                let _ = this.update(cx, Self::start);
            }));
        }
    }

    fn stop(&mut self) {
        if let Some(run) = self.run.take() {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stop();
        let Some(root) = self.root.clone() else {
            return;
        };
        let text = self.query.read(cx).value().to_string();
        self.clear();
        if text.is_empty() {
            cx.notify();
            return;
        }
        self.status = Status::Searching;

        let query = SearchQuery {
            text,
            case_sensitive: self.options.case_sensitive,
            whole_word: self.options.whole_word,
            regex: self.options.regex,
        };
        self.searched = Some(query.clone());
        self.refresh_replacer(cx);
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        let worker_cancel = Arc::clone(&cancel);
        cx.background_spawn(async move {
            let result = vireo_search::search(
                &root,
                &query,
                &SearchOptions::default(),
                &worker_cancel,
                |file| {
                    let _ = sender.send(Message::File(file));
                },
            );
            let _ = sender.send(Message::Done(result));
        })
        .detach();

        // The search library has no async interface, so the view polls the
        // channel instead of being woken per file.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL).await;
                let mut files = Vec::new();
                let mut done = None;
                loop {
                    match receiver.try_recv() {
                        Ok(Message::File(file)) => files.push(file),
                        Ok(Message::Done(result)) => {
                            done = Some(result);
                            break;
                        }
                        Err(TryRecvError::Empty) => break,
                        // The worker died without reporting.
                        Err(TryRecvError::Disconnected) => {
                            done = Some(Ok(SearchSummary::default()));
                            break;
                        }
                    }
                }
                let finished = done.is_some();
                let alive = this.update(cx, |this, cx| this.apply(files, done, cx));
                if finished || alive.is_err() {
                    break;
                }
            }
        });
        self.run = Some(Run {
            cancel,
            _poll: poll,
        });
        cx.notify();
    }

    fn apply(
        &mut self,
        files: Vec<FileMatches>,
        done: Option<Result<SearchSummary, SearchError>>,
        cx: &mut Context<Self>,
    ) {
        if !files.is_empty() {
            for file in files {
                self.insert(file);
            }
            self.rebuild_rows();
        }
        match done {
            Some(Ok(summary)) => {
                self.status = Status::Done {
                    truncated: summary.truncated,
                };
            }
            Some(Err(error)) => {
                self.clear();
                self.status = Status::Failed(describe_error(&error).into());
            }
            None => {}
        }
        cx.notify();
    }

    // Files arrive in no particular order; keeping them sorted by path
    // stops the list from reshuffling as results stream in.
    fn insert(&mut self, file: FileMatches) {
        let at = self
            .files
            .partition_point(|existing| existing.relative < file.relative);
        let group = FileGroup::new(file);
        self.matches += group.occurrences();
        self.files.insert(at, group);
    }

    fn clear(&mut self) {
        self.files.clear();
        self.rows.clear();
        self.matches = 0;
        self.selected = None;
        self.searched = None;
        self.replacer = None;
        self.status = Status::Idle;
    }

    fn rebuild_rows(&mut self) {
        self.rows = flatten(
            self.files
                .iter()
                .map(|file| (file.collapsed, file.lines.len())),
        );
    }

    fn toggle_file(&mut self, file: usize, cx: &mut Context<Self>) {
        if let Some(group) = self.files.get_mut(file) {
            group.collapsed = !group.collapsed;
            self.rebuild_rows();
            cx.notify();
        }
    }

    fn open_line(&mut self, file: usize, line: usize, cx: &mut Context<Self>) {
        let Some(group) = self.files.get(file) else {
            return;
        };
        let Some(hit) = group.lines.get(line) else {
            return;
        };
        let event = SearchPanelEvent::Open {
            path: group.path.clone(),
            line: hit.line,
            range: hit.open.clone(),
        };
        self.selected = Some((group.path.clone(), hit.line));
        cx.emit(event);
        cx.notify();
    }

    // --- Rendering -------------------------------------------------------

    fn render_toggle(
        &self,
        toggle: Toggle,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (icon, label, key, active) = match toggle {
            Toggle::CaseSensitive => (
                IconName::CaseSensitive,
                "Match Case",
                "C",
                self.options.case_sensitive,
            ),
            Toggle::WholeWord => (
                IconName::WholeWord,
                "Match Whole Word",
                "W",
                self.options.whole_word,
            ),
            Toggle::Regex => (
                IconName::Regex,
                "Use Regular Expression",
                "R",
                self.options.regex,
            ),
        };
        let tooltip: SharedString = format!("{label} ({})", alt_label(key)).into();
        let (hover, foreground) = (theme.list_hover, theme.foreground);

        div()
            .id(label)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(22.0))
            .rounded(px(4.0))
            .cursor_pointer()
            .when(active, |el| {
                el.bg(theme.primary.opacity(0.25)).text_color(foreground)
            })
            .when(!active, |el| {
                el.text_color(theme.muted_foreground)
                    .hover(move |style| style.bg(hover).text_color(foreground))
            })
            .child(Icon::new(icon).with_size(px(15.0)))
            .tooltip(vireo_ui::tooltip(tooltip))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle, cx)))
    }

    // The frame is drawn here rather than by the input so the focus border
    // can be matched to the rest of the chrome.
    fn render_field<S: IntoElement>(
        input: &Entity<InputState>,
        suffix: S,
        theme: &Theme,
        window: &Window,
        cx: &App,
    ) -> impl IntoElement + use<S> {
        let focused = input.focus_handle(cx).contains_focused(window, cx);
        div()
            .flex_none()
            .h(px(28.0))
            .w_full()
            .rounded(px(4.0))
            .border_1()
            .border_color(if focused { theme.ring } else { theme.border })
            .bg(theme.input_background())
            .child(
                Input::new(input)
                    .appearance(false)
                    .with_size(Size::Small)
                    .size_full()
                    .px(px(6.0))
                    .text_size(px(TEXT_SIZE))
                    .suffix(suffix),
            )
    }

    // The query field, and under it the replace field when shown, beside the
    // chevron that shows it.
    fn render_inputs(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let toggles = h_flex()
            .gap_0p5()
            .child(self.render_toggle(Toggle::CaseSensitive, theme, cx))
            .child(self.render_toggle(Toggle::WholeWord, theme, cx))
            .child(self.render_toggle(Toggle::Regex, theme, cx));
        let fields = v_flex()
            .flex_1()
            .min_w(px(0.0))
            .gap_1()
            .child(Self::render_field(&self.query, toggles, theme, window, cx))
            .when(self.show_replace, |el| {
                let replace_all = self.render_replace_all(theme, cx);
                el.child(Self::render_field(
                    &self.replacement,
                    replace_all,
                    theme,
                    window,
                    cx,
                ))
            });
        h_flex()
            .items_stretch()
            .gap_1()
            .child(self.render_chevron(theme, cx))
            .child(fields)
    }

    fn render_status(&self, theme: &Theme) -> Option<AnyElement> {
        let line = div().px_2().pb_1().text_size(px(12.0));
        match &self.status {
            Status::Failed(message) => Some(
                line.text_color(theme.danger)
                    .child(message.clone())
                    .into_any_element(),
            ),
            status => summary_text(
                status,
                self.matches,
                self.files.len(),
                SearchOptions::default().max_results,
            )
            .map(|text| {
                line.text_color(theme.muted_foreground)
                    .child(text)
                    .into_any_element()
            }),
        }
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        range
            .filter_map(|index| {
                let row = *self.rows.get(index)?;
                Some(match row {
                    Row::File(file) => self.render_file(index, file, &theme, cx),
                    Row::Line { file, line } => self.render_line(index, file, line, &theme, cx),
                })
            })
            .collect()
    }

    fn render_file(
        &self,
        index: usize,
        file: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.files[file];
        let hover = theme.list_hover;
        let replace = self.show_replace.then(|| {
            let button = row_button(
                ("replace-file", index),
                IconName::ReplaceAll,
                "Replace in File",
                theme,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.replace_file(file, cx);
            }));
            hover_overlay(button, hover)
        });
        let chevron = if group.collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };

        h_flex()
            .id(("file", index))
            .group(ROW_GROUP)
            .relative()
            .h(px(ROW_HEIGHT))
            .w_full()
            .px_2()
            .gap_1()
            .overflow_hidden()
            .cursor_pointer()
            .text_size(px(TEXT_SIZE))
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(chevron)
                    .with_size(px(14.0))
                    .text_color(theme.muted_foreground),
            )
            .child(
                Icon::new(IconName::File)
                    .with_size(px(14.0))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(group.name.clone()),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(group.directory.clone()),
            )
            .child(
                div()
                    .ml_auto()
                    .pl_2()
                    .flex_none()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(group.occurrences().to_string()),
            )
            .children(replace)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(file, cx)))
            .into_any_element()
    }

    fn render_line(
        &self,
        index: usize,
        file: usize,
        line: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.files[file];
        let hit = &group.lines[line];
        let is_selected = self
            .selected
            .as_ref()
            .is_some_and(|(path, number)| path == &group.path && *number == hit.line);
        let hover = theme.list_hover;
        let text = self.line_text(hit, theme);
        let replace = self.show_replace.then(|| {
            let button = row_button(("replace-line", index), IconName::Replace, "Replace", theme)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.replace_line(file, line, cx);
                }));
            let background = if is_selected {
                theme.list_active
            } else {
                hover
            };
            hover_overlay(button, background)
        });

        h_flex()
            .id(("line", index))
            .group(ROW_GROUP)
            .relative()
            .h(px(ROW_HEIGHT))
            .w_full()
            // Lines sit under the file name, past the chevron and icon.
            .pl(px(38.0))
            .pr_2()
            .cursor_pointer()
            .text_size(px(TEXT_SIZE))
            .when(is_selected, |el| el.bg(theme.list_active))
            .when(!is_selected, |el| el.hover(move |style| style.bg(hover)))
            .child(
                div()
                    .min_w(px(0.0))
                    .truncate()
                    .text_color(theme.foreground)
                    .child(text),
            )
            .children(replace)
            .on_click(cx.listener(move |this, _, _, cx| this.open_line(file, line, cx)))
            .into_any_element()
    }
}

impl Focusable for SearchPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

impl Render for SearchPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let root = v_flex()
            .key_context(KEY_CONTEXT)
            .size_full()
            .text_color(theme.foreground)
            .text_size(px(TEXT_SIZE));

        if self.root.is_none() {
            return root
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_color(theme.muted_foreground)
                        .child("Open a folder to search its files."),
                )
                .into_any_element();
        }

        let results = if self.rows.is_empty() {
            div().flex_1().into_any_element()
        } else {
            let list = uniform_list(
                "search-results",
                self.rows.len(),
                cx.processor(|this, range, _, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full();
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .child(list)
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
        };

        root.on_action(cx.listener(|this, _: &ToggleCaseSensitive, _, cx| {
            this.toggle(Toggle::CaseSensitive, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleWholeWord, _, cx| {
            this.toggle(Toggle::WholeWord, cx);
        }))
        .on_action(cx.listener(|this, _: &ToggleRegex, _, cx| {
            this.toggle(Toggle::Regex, cx);
        }))
        .on_action(cx.listener(|this, _: &ReplaceAll, window, cx| {
            if this.show_replace {
                this.replace_all(window, cx);
            }
        }))
        .child(
            div()
                .flex_none()
                .p_2()
                .child(self.render_inputs(&theme, window, cx)),
        )
        .children(self.render_status(&theme))
        .child(results)
        .into_any_element()
    }
}

impl FileGroup {
    fn new(file: FileMatches) -> Self {
        let (directory, name) = split_relative(&file.relative);
        Self {
            name: name.to_owned().into(),
            directory: directory.to_owned().into(),
            lines: file.lines.into_iter().map(LineHit::new).collect(),
            path: file.path,
            relative: file.relative,
            collapsed: false,
        }
    }

    /// Matches in the file; a line can hold several.
    fn occurrences(&self) -> usize {
        self.lines
            .iter()
            .map(|hit| hit.found.ranges.len().max(1))
            .sum()
    }
}

impl LineHit {
    fn new(line: LineMatch) -> Self {
        let open = line
            .ranges
            .first()
            .map_or(line.offset..line.offset, |range| {
                range.start + line.offset..range.end + line.offset
            });
        let (text, ranges) = display_line(&line.text, &line.ranges);
        Self {
            line: line.line,
            text: text.into(),
            ranges,
            open,
            found: line,
        }
    }
}

// --- Pure helpers ------------------------------------------------------

// Flattens files and their lines into list rows. A collapsed file keeps its
// header row only. Each item is `(collapsed, line count)`.
fn flatten(files: impl Iterator<Item = (bool, usize)>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (file, (collapsed, lines)) in files.enumerate() {
        rows.push(Row::File(file));
        if !collapsed {
            rows.extend((0..lines).map(|line| Row::Line { file, line }));
        }
    }
    rows
}

// Prepares a matched line for a single-line row: leading whitespace goes,
// and a match far from the start is brought into view behind an ellipsis so
// truncation at the right edge cannot hide it. Match ranges are remapped.
fn display_line(text: &str, ranges: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let (start, prefix) = visible_start(text, ranges.first().map(|first| first.start));
    let display = format!("{prefix}{}", &text[start..]);
    let ranges = ranges
        .iter()
        .filter_map(|range| to_display(range, start, prefix))
        .collect();
    (display, ranges)
}

// Where the shown part of `text` starts, and what leads it: nothing, or an
// ellipsis when `first`, the start of the first match, is far from the start.
fn visible_start(text: &str, first: Option<usize>) -> (usize, &'static str) {
    let indent = text.len() - text.trim_start().len();
    match first {
        Some(first) if first.saturating_sub(indent) > LEAD_CONTEXT => {
            (text.floor_char_boundary(first - LEAD_CONTEXT), ELLIPSIS)
        }
        _ => (indent, ""),
    }
}

// The range of `text` as it reads in the shown part, `None` when it lies in
// what was cut. A match inside the trimmed indentation keeps only what shows.
fn to_display(range: &Range<usize>, start: usize, prefix: &str) -> Option<Range<usize>> {
    (range.end > start)
        .then(|| range.start.max(start) - start + prefix.len()..range.end - start + prefix.len())
}

// Splits `a/b/c.rs` into (`a/b`, `c.rs`).
fn split_relative(relative: &str) -> (&str, &str) {
    relative.rsplit_once('/').unwrap_or(("", relative))
}

fn summary_text(status: &Status, matches: usize, files: usize, limit: usize) -> Option<String> {
    match status {
        Status::Idle | Status::Failed(_) => None,
        Status::Searching => Some("Searching\u{2026}".to_owned()),
        Status::Done { truncated: true } => {
            Some(format!("Results limited to {}", thousands(limit)))
        }
        Status::Done { truncated: false } if matches == 0 => Some("No results".to_owned()),
        Status::Done { truncated: false } => Some(format!(
            "{} {} in {} {}",
            thousands(matches),
            plural(matches, "result", "results"),
            thousands(files),
            plural(files, "file", "files"),
        )),
    }
}

fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 { one } else { many }
}

fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

// The regex engine reports parse errors as a multi-line block with the
// offending pattern; only its final `error:` line fits under the input.
fn describe_error(error: &SearchError) -> String {
    match error {
        SearchError::InvalidRegex(source) => {
            let message = source.to_string();
            let detail = message
                .lines()
                .rev()
                .find_map(|line| line.trim().strip_prefix("error:"))
                .map_or_else(|| message.lines().next().unwrap_or_default(), str::trim);
            format!("Invalid regular expression: {detail}")
        }
        SearchError::EmptyQuery => error.to_string(),
    }
}

fn alt_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("\u{2325}{key}")
    } else {
        format!("Alt+{key}")
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn one_range(range: Range<usize>) -> Vec<Range<usize>> {
        std::iter::once(range).collect()
    }

    #[test]
    fn collapsed_files_keep_only_their_header() {
        let rows = flatten([(false, 2), (true, 3), (false, 1)].into_iter());
        assert_eq!(
            rows,
            vec![
                Row::File(0),
                Row::Line { file: 0, line: 0 },
                Row::Line { file: 0, line: 1 },
                Row::File(1),
                Row::File(2),
                Row::Line { file: 2, line: 0 },
            ]
        );
    }

    #[test]
    fn no_files_make_no_rows() {
        assert_eq!(flatten(std::iter::empty()), Vec::<Row>::new());
    }

    #[test]
    fn leading_whitespace_is_trimmed_and_ranges_follow() {
        let text = "    \tlet value = 1;";
        let at = text.find("value").unwrap_or_default();
        let (display, ranges) = display_line(text, &one_range(at..at + 5));
        assert_eq!(display, "let value = 1;");
        assert_eq!(&display[ranges[0].clone()], "value");
    }

    #[test]
    fn a_match_inside_the_indentation_is_clamped() {
        let (display, ranges) = display_line("    x", &one_range(0..5));
        assert_eq!(display, "x");
        assert_eq!(ranges, one_range(0..1));
    }

    #[test]
    fn a_distant_match_is_brought_into_view() {
        let text = format!("{}needle{}", "a".repeat(100), "b".repeat(10));
        let at = 100;
        let (display, ranges) = display_line(&text, &one_range(at..at + 6));
        assert!(display.starts_with(ELLIPSIS));
        assert_eq!(&display[ranges[0].clone()], "needle");
        assert!(ranges[0].start <= ELLIPSIS.len() + LEAD_CONTEXT);
    }

    #[test]
    fn eliding_respects_char_boundaries() {
        let text = format!("{}needle", "\u{e9}".repeat(40));
        let at = text.len() - 6;
        let (display, ranges) = display_line(&text, &one_range(at..at + 6));
        assert_eq!(&display[ranges[0].clone()], "needle");
    }

    #[test]
    fn open_range_is_in_full_line_offsets() {
        let hit = LineHit::new(LineMatch {
            line: 7,
            text: "cut needle here".to_owned(),
            offset: 500,
            ranges: one_range(4..10),
        });
        assert_eq!(hit.open, 504..510);
        assert_eq!(hit.line, 7);
    }

    #[test]
    fn relative_paths_split_into_directory_and_name() {
        assert_eq!(
            split_relative("crates/search/src/text.rs"),
            ("crates/search/src", "text.rs")
        );
        assert_eq!(split_relative("Cargo.toml"), ("", "Cargo.toml"));
    }

    #[test]
    fn summary_covers_every_state() {
        let limit = 10_000;
        assert_eq!(summary_text(&Status::Idle, 0, 0, limit), None);
        assert_eq!(
            summary_text(&Status::Searching, 3, 1, limit).as_deref(),
            Some("Searching\u{2026}")
        );
        assert_eq!(
            summary_text(&Status::Done { truncated: false }, 0, 0, limit).as_deref(),
            Some("No results")
        );
        assert_eq!(
            summary_text(&Status::Done { truncated: false }, 1, 1, limit).as_deref(),
            Some("1 result in 1 file")
        );
        assert_eq!(
            summary_text(&Status::Done { truncated: false }, 1234, 56, limit).as_deref(),
            Some("1,234 results in 56 files")
        );
        assert_eq!(
            summary_text(&Status::Done { truncated: true }, 10_000, 90, limit).as_deref(),
            Some("Results limited to 10,000")
        );
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn regex_errors_are_reduced_to_their_reason() {
        let query = SearchQuery {
            text: "(".to_owned(),
            case_sensitive: false,
            whole_word: false,
            regex: true,
        };
        let error = vireo_search::search(
            Path::new("."),
            &query,
            &SearchOptions::default(),
            &AtomicBool::new(true),
            |_| {},
        )
        .expect_err("an unclosed group is not a valid pattern");
        let message = describe_error(&error);
        assert!(
            message.starts_with("Invalid regular expression: "),
            "{message}"
        );
        assert!(!message.contains('\n'), "{message}");
    }
}
