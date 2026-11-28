//! Project-wide text search panel.

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

use vireo_search::{
    FileMatches, LineMatch, MultiSearch, Replacement, SearchError, SearchOptions, SearchQuery,
    SearchSummary, TextSearch,
};
// The derive inside `actions!` expands to `gpui::...` paths.
use vireo_ui::form::{FieldSize, IconButton, SearchField, TextField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled, Subscription, Task,
    UniformListScrollHandle, Window, actions, div, uniform_list,
};
use vireo_ui::list::{Disclosure, Guides, ListRow, Scope, TREE_GROUP};
use vireo_ui::loading::{Loading, SkeletonRows};
use vireo_ui::sidebar::{EmptyState, SummaryLine, controls, toolbar};
use vireo_ui::tool_strip::Tool;

use crate::file_icons;
use crate::tree_guides::{self, indent};

mod filters;
mod replace;

use filters::Filters;
pub(crate) use replace::{ReplaceReport, ReplaceRequest, ReplaceScope, describe};
use vireo_ui::zoom::zoomed;

const KEY_CONTEXT: &str = "SearchPanel";
const DEBOUNCE: Duration = Duration::from_millis(150);
// How often results found on the worker thread are pulled into the view.
const POLL: Duration = Duration::from_millis(40);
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

/// A folder the panel searches, with how it is searched.
#[derive(Clone)]
pub(crate) struct SearchRoot {
    /// What the folder is called in the results.
    pub name: String,
    pub root: PathBuf,
    pub search: Arc<dyn TextSearch>,
}

struct FileGroup {
    /// Which of the panel's folders holds the file.
    root: usize,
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
    /// The header of a folder's results, shown when there are several folders.
    Root(usize),
    File(usize),
    Line {
        file: usize,
        line: usize,
    },
}

pub(crate) struct SearchPanel {
    // The folders whose files are searched, on this machine or on another;
    // none while no folder is open.
    roots: Vec<SearchRoot>,
    // The folder a search was limited to from its tree, with the filter that
    // did it, which counts only while the filter says so still.
    scoped: Option<(PathBuf, String)>,
    // The folders whose results are folded away.
    folded: HashSet<usize>,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    show_replace: bool,
    filters: Filters,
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
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<SearchPanelEvent> for SearchPanel {}

/// The tools over the results, for the sidebar's header: searching again,
/// emptying the search, and folding the files.
pub(crate) fn tools(panel: &Entity<SearchPanel>) -> Vec<Tool> {
    vec![
        Tool::new("search-again", IconName::RefreshCw, "Search Again")
            .on_view(panel, |this, _, cx| this.search_again(cx)),
        Tool::new("search-clear", IconName::ListX, "Clear Search Results")
            .on_view(panel, SearchPanel::clear_results),
        Tool::new("search-collapse", IconName::ChevronsDownUp, "Collapse All")
            .on_view(panel, |this, _, cx| this.fold_all(true, cx)),
        Tool::new("search-expand", IconName::ChevronsUpDown, "Expand All")
            .on_view(panel, |this, _, cx| this.fold_all(false, cx)),
    ]
}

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
        let (filters, [include_events, exclude_events]) = Filters::new(window, cx);
        Self {
            roots: Vec::new(),
            scoped: None,
            folded: HashSet::new(),
            query,
            replacement,
            show_replace: false,
            filters,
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
            _subscriptions: [
                query_events,
                replacement_events,
                include_events,
                exclude_events,
            ],
        }
    }

    /// Sets which folders are searched, in the order their results come,
    /// none when no folder is open. Results of the previous folders are
    /// dropped.
    pub(crate) fn set_search(&mut self, roots: Vec<SearchRoot>, cx: &mut Context<Self>) {
        self.roots = roots;
        self.scoped = None;
        self.folded.clear();
        self.debounce = None;
        self.stop();
        self.clear();
        cx.notify();
    }

    /// Limits the search to the files inside `folder`, a path relative to
    /// `root`, one of the searched folders, and searches again. Only `root`
    /// is searched, for as long as the filter stays as this set it.
    pub(crate) fn scope_to_folder(
        &mut self,
        root: &Path,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let glob = filters::folder_glob(folder);
        self.scoped = Some((root.to_path_buf(), glob.clone()));
        self.filters.include_only(glob, window, cx);
        self.schedule(true, cx);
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

    /// Searches again for the query that is typed.
    pub(crate) fn search_again(&mut self, cx: &mut Context<Self>) {
        self.schedule(true, cx);
    }

    /// Empties the query and drops the results.
    pub(crate) fn clear_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_query("", window, cx);
    }

    /// Folds every file to its header, or unfolds them all.
    pub(crate) fn fold_all(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        for group in &mut self.files {
            group.collapsed = collapsed;
        }
        self.rebuild_rows();
        cx.notify();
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

    fn toggle_filters(&mut self, cx: &mut Context<Self>) {
        self.filters.shown = !self.filters.shown;
        cx.notify();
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
        if self.roots.is_empty() {
            return;
        }
        let text = self.query.read(cx).value().to_string();
        self.clear();
        if text.is_empty() {
            cx.notify();
            return;
        }
        let globs = self.filters.globs(cx);
        let searched = self.searched_roots(&globs.include);
        let search: Arc<dyn TextSearch> = match searched.as_slice() {
            [] => return,
            [only] => Arc::clone(only),
            several => Arc::new(MultiSearch::new(several.to_vec())),
        };
        // The filter fields say what is wrong; there is nothing to search yet.
        if !globs.is_valid() {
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
        let options = SearchOptions {
            include: globs.include,
            exclude: globs.exclude,
            ..SearchOptions::default()
        };
        cx.background_spawn(async move {
            let result = search.search(&query, &options, &worker_cancel, &|file| {
                let _ = sender.send(Message::File(file));
            });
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

    /// How each folder to search is searched: all of them, or the one the
    /// search was limited to from its tree while the filter still says so.
    fn searched_roots(&self, include: &[String]) -> Vec<Arc<dyn TextSearch>> {
        let scope = scope_of(self.scoped.as_ref(), include);
        self.roots
            .iter()
            .filter(|searched| scope.is_none_or(|root| root == searched.root))
            .map(|searched| Arc::clone(&searched.search))
            .collect()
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

    // Files arrive in no particular order; keeping them sorted by folder and
    // path stops the list from reshuffling as results stream in.
    fn insert(&mut self, file: FileMatches) {
        let root = self.root_of(&file.path);
        let at = self.files.partition_point(|existing| {
            (existing.root, existing.relative.as_str()) < (root, file.relative.as_str())
        });
        let group = FileGroup::new(root, file);
        self.matches += group.occurrences();
        self.files.insert(at, group);
    }

    /// Which of the searched folders holds `path`; the first when none does.
    fn root_of(&self, path: &Path) -> usize {
        crate::roots::innermost(
            self.roots.iter().map(|searched| searched.root.as_path()),
            path,
        )
        .unwrap_or_default()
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
                .map(|file| (file.root, file.collapsed, file.lines.len())),
            self.roots.len() > 1,
            &self.folded,
        );
    }

    fn toggle_root(&mut self, root: usize, cx: &mut Context<Self>) {
        if !self.folded.remove(&root) {
            self.folded.insert(root);
        }
        self.rebuild_rows();
        cx.notify();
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

    fn render_toggle(&self, toggle: Toggle, cx: &mut Context<Self>) -> IconButton {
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
        IconButton::new(label, icon)
            .tooltip(label)
            .shortcut(alt_label(key))
            .toggled(active)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(toggle, cx)))
    }

    /// The fields, each in a row of its own at the same margins, and under them the line that
    /// says how the search went, with the buttons that show the replace and the filter fields.
    fn render_controls(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let field = |field: AnyElement| toolbar().child(div().flex_1().min_w_0().child(field));
        let query = SearchField::new("search-query", &self.query)
            .size(FieldSize::Small)
            .toggle(self.render_toggle(Toggle::CaseSensitive, cx))
            .toggle(self.render_toggle(Toggle::WholeWord, cx))
            .toggle(self.render_toggle(Toggle::Regex, cx));
        controls()
            .child(field(query.into_any_element()))
            .when(self.show_replace, |el| {
                el.child(field(
                    TextField::new("search-replacement", &self.replacement)
                        .size(FieldSize::Small)
                        .trailing(self.render_replace_all(cx))
                        .into_any_element(),
                ))
            })
            .when(self.filters.shown, |el| {
                el.child(field(self.filters.render(cx).into_any_element()))
            })
            .child(self.render_status(theme, cx))
    }

    /// Where a search looks, for the line that is empty before one: the folder, or how many.
    fn scope_text(&self) -> String {
        match self.roots.as_slice() {
            [root] => format!("Find in {}", root.name),
            roots => format!("Find in {} folders", roots.len()),
        }
    }

    /// The line that says how the search went: what it found, that it is going on, or why it
    /// failed.
    fn render_status(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let text: AnyElement = match &self.status {
            Status::Searching => Loading::new("Searching").into_any_element(),
            Status::Failed(message) => div()
                .text_color(theme.danger)
                .child(message.clone())
                .into_any_element(),
            status => div()
                .child(
                    summary_text(
                        status,
                        self.matches,
                        self.files.len(),
                        SearchOptions::default().max_results,
                    )
                    .unwrap_or_else(|| self.scope_text()),
                )
                .into_any_element(),
        };
        SummaryLine::new(text).actions([
            self.render_replace_toggle(cx),
            filters::render_toggle(self.filters.shown, self.filters.is_active(cx), cx),
        ])
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let scope = self.guide_scope(range.end, cx);
        range
            .filter_map(|index| {
                let row = *self.rows.get(index)?;
                let guides = tree_guides::guides(index, self.depth(row), scope.as_ref(), cx);
                Some(match row {
                    Row::Root(root) => self.render_root(index, root, cx),
                    Row::File(file) => self.render_file(index, file, guides, cx),
                    Row::Line { file, line } => {
                        self.render_line(index, (file, line), guides, &theme, cx)
                    }
                })
            })
            .collect()
    }

    /// How many folders a row is in, see [`depth_of`].
    fn depth(&self, row: Row) -> usize {
        depth_of(row, self.roots.len() > 1)
    }

    /// The file around the selected line, whose guide shows stronger, as far as the rows before
    /// `limit`.
    fn guide_scope(&self, limit: usize, cx: &App) -> Option<Scope> {
        let (path, number) = self.selected.as_ref()?;
        let selected = self.rows.iter().position(|row| match *row {
            Row::Line { file, line } => {
                let group = &self.files[file];
                &group.path == path && group.lines[line].line == *number
            }
            _ => false,
        });
        tree_guides::scope(
            self.rows.len(),
            selected,
            limit,
            |row| self.depth(self.rows[row]),
            cx,
        )
    }

    /// The header over the results of one folder, when there are several.
    fn render_root(&self, index: usize, root: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let matches: usize = self
            .files
            .iter()
            .filter(|file| file.root == root)
            .map(FileGroup::occurrences)
            .sum();
        let open = !self.folded.contains(&root);
        ListRow::new(("root", index))
            .w_full()
            .disclosure(if open {
                Disclosure::Expanded
            } else {
                Disclosure::Collapsed
            })
            .icon(if open {
                IconName::FolderOpen
            } else {
                IconName::FolderClosed
            })
            .label(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child(
                        self.roots
                            .get(root)
                            .map_or_else(String::new, |r| r.name.clone()),
                    ),
            )
            .trailing(
                div()
                    .text_size(zoomed(11.5))
                    .text_color(theme.muted_foreground)
                    .child(matches.to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_root(root, cx)))
            .into_any_element()
    }

    fn render_file(
        &self,
        index: usize,
        file: usize,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.files[file];
        let replace = self.show_replace.then(|| {
            IconButton::new(("replace-file", index), IconName::ReplaceAll)
                .tooltip("Replace in File")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.replace_file(file, cx);
                }))
        });
        ListRow::new(("file", index))
            .w_full()
            .indent(indent(self.depth(Row::File(file))))
            .when_some(guides, ListRow::guides)
            .disclosure(if group.collapsed {
                Disclosure::Collapsed
            } else {
                Disclosure::Expanded
            })
            .file_icon(file_icons::of_name(&group.name, IconName::File, cx))
            .label(group.name.clone())
            .detail(group.directory.clone())
            .trailing(
                div()
                    .text_size(zoomed(11.5))
                    .text_color(cx.theme().muted_foreground)
                    .child(group.occurrences().to_string()),
            )
            .actions(replace)
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_file(file, cx)))
            .into_any_element()
    }

    fn render_line(
        &self,
        index: usize,
        (file, line): (usize, usize),
        guides: Option<Guides>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let group = &self.files[file];
        let hit = &group.lines[line];
        let is_selected = self
            .selected
            .as_ref()
            .is_some_and(|(path, number)| path == &group.path && *number == hit.line);
        let replace = self.show_replace.then(|| {
            IconButton::new(("replace-line", index), IconName::Replace)
                .tooltip("Replace")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.replace_line(file, line, cx);
                }))
        });
        ListRow::new(("line", index))
            .w_full()
            // Lines sit one level in under their file, as the guide of its chevron shows.
            .disclosure(Disclosure::Leaf)
            .indent(indent(self.depth(Row::Line { file, line })))
            .when_some(guides, ListRow::guides)
            .selected(is_selected)
            .label(div().text_color(theme.foreground).child(self.line_text(hit, theme)))
            .actions(replace)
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let root = v_flex()
            .key_context(KEY_CONTEXT)
            .size_full()
            .text_color(theme.foreground)
            .text_size(zoomed(TEXT_SIZE));

        if self.roots.is_empty() {
            return root
                .child(
                    EmptyState::new(IconName::FolderOpen, "No folder open")
                        .hint("Open a folder to search its files."),
                )
                .into_any_element();
        }

        let results = if self.rows.is_empty() && self.status == Status::Searching {
            // Files with lines under them are coming, shaped as the results are.
            div()
                .flex_1()
                .overflow_hidden()
                .child(SkeletonRows::new(6).row_height(22.0))
                .into_any_element()
        } else if self.rows.is_empty() {
            div().flex_1().into_any_element()
        } else {
            let list = uniform_list(
                "search-results",
                self.rows.len(),
                cx.processor(|this, range, _, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .px_1();
            div()
                .relative()
                .flex_1()
                .min_h(zoomed(0.0))
                .child(list)
                .group(TREE_GROUP)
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
        .child(self.render_controls(&theme, cx))
        .child(results)
        .into_any_element()
    }
}

impl FileGroup {
    fn new(root: usize, file: FileMatches) -> Self {
        let (directory, name) = split_relative(&file.relative);
        Self {
            root,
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

// The folder a search is limited to: the one it was limited to from its tree,
// while the include filter is still the one that did it.
fn scope_of<'a>(scoped: Option<&'a (PathBuf, String)>, include: &[String]) -> Option<&'a Path> {
    scoped
        .filter(|(_, glob)| include == std::slice::from_ref(glob))
        .map(|(root, _)| root.as_path())
}

// Flattens files and their lines into list rows. A collapsed file keeps its
// header row only. Each item is `(folder, collapsed, line count)`, in order of
// folder. With `headers`, each folder's files come under a row of its own,
// which hides them when the folder is in `folded`.
fn flatten(
    files: impl Iterator<Item = (usize, bool, usize)>,
    headers: bool,
    folded: &HashSet<usize>,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut under = None;
    for (file, (root, collapsed, lines)) in files.enumerate() {
        if headers && under != Some(root) {
            under = Some(root);
            rows.push(Row::Root(root));
        }
        if headers && folded.contains(&root) {
            continue;
        }
        rows.push(Row::File(file));
        if !collapsed {
            rows.extend((0..lines).map(|line| Row::Line { file, line }));
        }
    }
    rows
}

// How many levels a row is in: the files are under the header of their folder when there are
// `headers`, and the lines are under their file.
fn depth_of(row: Row, headers: bool) -> usize {
    let files = usize::from(headers);
    match row {
        Row::Root(_) => 0,
        Row::File(_) => files,
        Row::Line { .. } => files + 1,
    }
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
        Status::Idle | Status::Searching | Status::Failed(_) => None,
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
        SearchError::EmptyQuery | SearchError::InvalidGlob(_) | SearchError::Failed(_) => {
            error.to_string()
        }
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
    fn lines_are_a_level_in_under_their_file_and_files_under_their_folder() {
        let line = Row::Line { file: 0, line: 0 };
        assert_eq!(depth_of(Row::File(0), false), 0);
        assert_eq!(depth_of(line, false), 1);
        assert_eq!(depth_of(Row::Root(0), true), 0);
        assert_eq!(depth_of(Row::File(0), true), 1);
        assert_eq!(depth_of(line, true), 2);
    }

    #[test]
    fn collapsed_files_keep_only_their_header() {
        let rows = flatten(
            [(0, false, 2), (0, true, 3), (0, false, 1)].into_iter(),
            false,
            &HashSet::new(),
        );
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
        assert_eq!(
            flatten(std::iter::empty(), false, &HashSet::new()),
            Vec::<Row>::new()
        );
    }

    #[test]
    fn each_folder_has_a_header_of_its_own_when_there_are_several() {
        let files = [(0, false, 1), (0, true, 2), (1, false, 1)];

        let rows = flatten(files.into_iter(), true, &HashSet::new());

        assert_eq!(
            rows,
            vec![
                Row::Root(0),
                Row::File(0),
                Row::Line { file: 0, line: 0 },
                Row::File(1),
                Row::Root(1),
                Row::File(2),
                Row::Line { file: 2, line: 0 },
            ]
        );
    }

    #[test]
    fn a_folded_folder_keeps_its_header_only() {
        let files = [(0, false, 1), (1, false, 1)];

        let rows = flatten(files.into_iter(), true, &HashSet::from([0]));

        assert_eq!(
            rows,
            vec![
                Row::Root(0),
                Row::Root(1),
                Row::File(1),
                Row::Line { file: 1, line: 0 },
            ]
        );
    }

    #[test]
    fn a_search_limited_to_a_folder_ends_with_the_filter_that_did_it() {
        let scoped = (PathBuf::from("/w/api"), "src/**".to_owned());
        let of = |include: &[&str]| {
            let include: Vec<String> = include.iter().map(|glob| (*glob).to_owned()).collect();
            scope_of(Some(&scoped), &include).map(Path::to_path_buf)
        };

        assert_eq!(of(&["src/**"]), Some(PathBuf::from("/w/api")));
        assert_eq!(of(&["*.rs"]), None);
        assert_eq!(of(&[]), None);
        assert_eq!(scope_of(None, &[]), None);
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
        // A search in progress shows a spinner, not a summary.
        assert_eq!(summary_text(&Status::Searching, 3, 1, limit), None);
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
