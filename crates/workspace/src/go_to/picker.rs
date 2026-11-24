//! The picker itself: a query box over sections of hits that fill in as
//! their sources answer.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use vireo_git::Branch;
use vireo_search::{Boost, PathSearch};
use vireo_ui::form::FieldSize;
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled,
    StyledText, Subscription, Task, UniformListScrollHandle, Window, actions, div, px,
    uniform_list,
};
use vireo_ui::list::{CountBadge, ListRow};

use super::entries::{
    CommandEntry, SymbolEntry, WorkspaceEntry, branch_hits, command_hits, prefix_hits,
    suggested_hits, symbol_hits, workspace_hits,
};
use super::files::file_hit;
use super::list::{self, Group, Hit, Key, Row, Section, Target};
use super::query::{Jump, Mode, Query, split_jump};
use crate::quick_input::{label_text, palette_field};

const KEY_CONTEXT: &str = "GoTo";
const WIDTH: f32 = 640.0;
const INPUT_HEIGHT: f32 = 40.0;
const ROW_HEIGHT: f32 = FieldSize::Medium.height();
// Inset of the list from the panel edge, so the selected row floats free of
// the border.
const LIST_INSET: f32 = 4.0;
const VISIBLE_ROWS: usize = 13;
const PAGE: isize = 10;

/// The most files one search keeps.
const FILE_LIMIT: usize = 200;

/// How long typing pauses before the language servers are asked for symbols.
const WORKSPACE_DEBOUNCE: Duration = Duration::from_millis(180);

actions!(
    go_to,
    [
        SelectNext,
        SelectPrevious,
        SelectNextPage,
        SelectPreviousPage,
        NextSection,
        PreviousSection,
        Confirm,
        ConfirmBeside,
        Cancel
    ]
);

/// Registers the picker's key bindings. Call once at startup.
///
/// The bindings live in the `GoTo` context, which is an ancestor of the
/// query input. The input binds the same keys in its own `Input` context; its
/// handlers either do nothing for a single-line field or let the action
/// propagate, and gpui then tries the next matching binding, ours.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("pagedown", SelectNextPage, context),
        KeyBinding::new("pageup", SelectPreviousPage, context),
        KeyBinding::new("tab", NextSection, context),
        KeyBinding::new("shift-tab", PreviousSection, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-enter"
            } else {
                "ctrl-enter"
            },
            ConfirmBeside,
            context,
        ),
        KeyBinding::new("escape", Cancel, context),
    ]);
}

/// What the picker asks of the workspace.
pub(crate) enum GoToEvent {
    /// The user chose a hit. `beside` opens it in another editor group.
    Chosen { target: Target, beside: bool },
    /// The box wants the workspace's symbols for this text; answer with
    /// [`GoTo::set_workspace_symbols`] and hand the request to
    /// [`GoTo::hold_lookup`], so a newer one cancels it.
    SearchWorkspace(String),
    /// The picker lost focus or was cancelled.
    Dismissed,
}

/// What the picker lists, known when it opens.
pub(crate) struct Sources {
    /// The folder the paths are relative to.
    pub root: PathBuf,
    /// Every file of the folder, `/`-separated and sorted.
    pub paths: Arc<[Arc<str>]>,
    /// What raises a file in the ranking beyond its match.
    pub boosts: Arc<[Boost]>,
    /// The files and places visited lately, best first.
    pub recent: Vec<Hit>,
    /// The name of the file being edited, which `:line` goes to.
    pub editing: Option<String>,
    /// The symbols of that file, when already known.
    pub symbols: Vec<SymbolEntry>,
    /// The commands that can be run.
    pub commands: Vec<CommandEntry>,
    /// The branches of the repository, once read; empty outside one.
    pub branches: Vec<Branch>,
    /// Whether a language server can list the symbols of the workspace.
    pub workspace: bool,
    /// What the box starts with, such as a prefix.
    pub query: String,
}

/// The files the last search found.
#[derive(Default)]
struct Found {
    /// The text they were searched for.
    text: String,
    hits: Vec<Hit>,
    total: usize,
}

/// What is known of the workspace's symbols.
#[derive(Default)]
struct WorkspaceFound {
    /// What the box asks the servers for now, if anything.
    wanted: Option<String>,
    /// What the symbols were found for.
    answered: Option<String>,
    entries: Vec<WorkspaceEntry>,
}

/// The picker over sections of hits.
pub(crate) struct GoTo {
    sources: Sources,
    input: Entity<InputState>,
    search: Arc<Mutex<PathSearch>>,
    files: Found,
    workspace: WorkspaceFound,
    /// Where the typed file query says to land, as in `main.rs:42`.
    jump: Option<Jump>,
    groups: Vec<Group>,
    rows: Vec<Row>,
    selected: usize,
    /// What the selection rests on, to keep it there as the list changes.
    key: Option<Key>,
    /// Whether the user moved the selection since the query last changed;
    /// until then it follows the first hit.
    moved: bool,
    /// Set when Enter came before the files for what was typed did: the
    /// hit on top is chosen once they are listed. Whether to open it beside.
    confirm_after: Option<bool>,
    expanded: HashSet<Section>,
    scroll: UniformListScrollHandle,
    // Replacing the task cancels the previous search, so only the latest
    // query ever delivers results.
    ranking: Task<()>,
    // Pauses before the servers are asked, and holds the request once they
    // are; replacing either cancels it.
    debounce: Task<()>,
    lookup: Task<()>,
    // Set once an event is out; a confirmed picker loses focus right after
    // and must not also report a dismissal.
    finished: bool,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<GoToEvent> for GoTo {}

impl Focusable for GoTo {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl GoTo {
    /// Creates a picker over `sources`. The query input is not focused yet.
    pub(crate) fn new(sources: Sources, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder("Search files, symbols and commands (? lists the prefixes)");
            state.set_value(sources.query.clone(), window, cx);
            state
        });
        let changed = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                this.query_changed(window, cx);
            }
        });
        let handle = input.focus_handle(cx);
        let blurred = cx.on_focus_out(&handle, window, |this, _, _, cx| this.dismiss(cx));

        let mut this = Self {
            sources,
            input,
            search: Arc::new(Mutex::new(PathSearch::new())),
            files: Found::default(),
            workspace: WorkspaceFound::default(),
            jump: None,
            groups: Vec::new(),
            rows: Vec::new(),
            selected: 0,
            key: None,
            moved: false,
            confirm_after: None,
            expanded: HashSet::new(),
            scroll: UniformListScrollHandle::new(),
            ranking: Task::ready(()),
            debounce: Task::ready(()),
            lookup: Task::ready(()),
            finished: false,
            _subscriptions: [changed, blurred],
        };
        this.query_changed(window, cx);
        this
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Reads the box again: what it asks for is searched, and what the
    /// other sections hold is matched against it at once.
    fn query_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        let query = Query::parse(&typed);
        self.moved = false;
        match query.mode {
            Mode::All => {
                let (file, jump) = split_jump(query.text);
                self.jump = jump;
                self.search_files(file.trim().to_owned(), window, cx);
            }
            Mode::Commands | Mode::Symbols | Mode::Workspace | Mode::Line | Mode::Help => {
                self.ranking = Task::ready(());
                self.files = Found::default();
                self.jump = None;
            }
        }
        self.sync_workspace(&query, cx);
        self.rebuild(cx);
    }

    /// Starts ranking the files for `text` in the background; the files of
    /// the last query stay listed until the new ones arrive.
    fn search_files(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if text.is_empty() {
            self.ranking = Task::ready(());
            self.files = Found::default();
            return;
        }
        if text == self.files.text {
            return;
        }
        let search = Arc::clone(&self.search);
        let paths = Arc::clone(&self.sources.paths);
        let boosts = Arc::clone(&self.sources.boosts);
        let root = self.sources.root.clone();
        self.ranking = cx.spawn_in(window, async move |this, cx| {
            let query = text.clone();
            let (hits, total) = cx
                .background_executor()
                .spawn(async move { rank(&search, &query, &paths, &boosts, &root) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.files = Found { text, hits, total };
                this.rebuild(cx);
                if let Some(beside) = this.confirm_after.take() {
                    this.confirm_at(this.selected, beside, window, cx);
                }
            })
            .ok();
        });
    }

    /// Asks for the workspace's symbols once typing pauses, when what is
    /// typed wants them; the ones found for the last text stay listed,
    /// narrowed to the new one, until the answer comes.
    fn sync_workspace(&mut self, query: &Query<'_>, cx: &mut Context<Self>) {
        let wanted = self
            .sources
            .workspace
            .then(|| query.workspace_search().map(str::to_owned))
            .flatten();
        if wanted == self.workspace.wanted {
            return;
        }
        self.workspace.wanted.clone_from(&wanted);
        // A request for what was typed before is of no use now.
        self.lookup = Task::ready(());
        let Some(text) = wanted else {
            self.debounce = Task::ready(());
            self.workspace.answered = None;
            self.workspace.entries.clear();
            return;
        };
        self.debounce = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WORKSPACE_DEBOUNCE).await;
            this.update(cx, |_, cx| cx.emit(GoToEvent::SearchWorkspace(text)))
                .ok();
        });
    }

    /// Keeps `lookup`, the request for the workspace's symbols, until a
    /// newer one replaces it.
    pub(crate) fn hold_lookup(&mut self, lookup: Task<()>) {
        self.lookup = lookup;
    }

    /// Lists the symbols found in the workspace for `text`, unless the box
    /// has moved on to something else.
    pub(crate) fn set_workspace_symbols(
        &mut self,
        text: &str,
        symbols: Vec<WorkspaceEntry>,
        cx: &mut Context<Self>,
    ) {
        if self.workspace.wanted.as_deref() != Some(text) {
            return;
        }
        self.workspace.answered = Some(text.to_owned());
        self.workspace.entries = symbols;
        self.rebuild(cx);
    }

    /// Whether the workspace's symbols for what is typed are still to come.
    fn looking(&self) -> bool {
        self.workspace.wanted.is_some() && self.workspace.wanted != self.workspace.answered
    }

    /// Lists the branches of the repository, as they are read.
    pub(crate) fn set_branches(&mut self, branches: Vec<Branch>, cx: &mut Context<Self>) {
        self.sources.branches = branches;
        self.rebuild(cx);
    }

    /// Replaces the symbols of the file being edited, as they arrive.
    pub(crate) fn set_symbols(&mut self, symbols: Vec<SymbolEntry>, cx: &mut Context<Self>) {
        self.sources.symbols = symbols;
        self.rebuild(cx);
    }

    /// The sections for what is typed now, in the order they are listed:
    /// what answers late goes last, so nothing moves under the selection.
    fn assemble(&self, query: &Query<'_>) -> Vec<Group> {
        let text = query.text.trim();
        match query.mode {
            Mode::Line => parse_line(text, self.sources.editing.as_deref())
                .map(|hit| vec![Group::new(Section::Line, vec![hit])])
                .unwrap_or_default(),
            Mode::Commands => vec![Group::new(
                Section::Commands,
                command_hits(&self.sources.commands, text),
            )],
            Mode::Symbols => vec![Group::new(
                Section::Symbols,
                symbol_hits(&self.sources.symbols, text),
            )],
            Mode::Help => vec![Group::new(Section::Prefixes, prefix_hits())],
            Mode::Workspace => vec![Group::new(
                Section::Workspace,
                workspace_hits(&self.workspace.entries, text),
            )],
            Mode::All if text.is_empty() => vec![
                Group::new(Section::Recent, self.sources.recent.clone()),
                Group::new(Section::Suggested, suggested_hits(&self.sources.commands)),
            ],
            Mode::All => {
                let jump = self.jump;
                let hits = self
                    .files
                    .hits
                    .iter()
                    .cloned()
                    .map(|hit| with_jump(hit, jump))
                    .collect();
                let mut files = Group::new(Section::Files, hits);
                files.total = self.files.total;
                let mut groups = vec![files];
                // A line asked for belongs to a file, not to symbols.
                if jump.is_none() {
                    groups.push(Group::new(
                        Section::Symbols,
                        symbol_hits(&self.sources.symbols, text),
                    ));
                    groups.push(Group::new(
                        Section::Commands,
                        command_hits(&self.sources.commands, text),
                    ));
                    groups.push(Group::new(
                        Section::Branches,
                        branch_hits(&self.sources.branches, text),
                    ));
                    groups.push(Group::new(
                        Section::Workspace,
                        workspace_hits(&self.workspace.entries, text),
                    ));
                }
                groups
            }
        }
    }

    /// Lists the sections again, keeping the selection on what it rests on
    /// when the user moved it there.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        let query = Query::parse(&typed);
        self.groups = self.assemble(&query);
        self.rows = list::rows(&self.groups, &self.expanded, query.mode == Mode::All);
        let kept = self
            .key
            .as_ref()
            .filter(|_| self.moved)
            .and_then(|key| list::find(&self.rows, &self.groups, key));
        self.selected = kept.or_else(|| list::first(&self.rows)).unwrap_or(0);
        self.key = list::key_of(&self.rows, &self.groups, self.selected);
        if kept.is_none() && !self.rows.is_empty() {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn select(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(at) = at else {
            return;
        };
        self.selected = at;
        self.moved = true;
        self.key = list::key_of(&self.rows, &self.groups, at);
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.select(list::step(&self.rows, self.selected, delta), cx);
    }

    /// Chooses the hit on line `at`, or shows the rest of its section.
    fn confirm_at(&mut self, at: usize, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        // The hit on top may not be the best one yet: wait for the files.
        if !self.moved && self.searching(&Query::parse(&self.text(cx))) {
            self.confirm_after = Some(beside);
            return;
        }
        match self.rows.get(at).copied() {
            Some(Row::Hit(group, hit)) => {
                let Some(hit) = self.groups.get(group).and_then(|group| group.hits.get(hit)) else {
                    return;
                };
                let target = hit.target.clone();
                // A prefix is typed, not chosen: the picker stays open.
                if let Target::Prefix(prefix) = target {
                    self.input.update(cx, |input, cx| {
                        input.set_value(prefix.to_string(), window, cx);
                    });
                    return;
                }
                self.finished = true;
                cx.emit(GoToEvent::Chosen { target, beside });
            }
            Some(Row::More(group)) => {
                if let Some(group) = self.groups.get(group) {
                    self.expanded.insert(group.section);
                }
                self.moved = true;
                self.rebuild(cx);
                // The first hit that was left out is where the row was.
                self.select(Some(at.min(self.rows.len().saturating_sub(1))), cx);
            }
            Some(Row::Header(_)) | None => {}
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if !self.finished {
            self.finished = true;
            cx.emit(GoToEvent::Dismissed);
        }
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }

    fn select_next_page(&mut self, _: &SelectNextPage, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(PAGE, cx);
    }

    fn select_previous_page(
        &mut self,
        _: &SelectPreviousPage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_selection(-PAGE, cx);
    }

    fn next_section(&mut self, _: &NextSection, _: &mut Window, cx: &mut Context<Self>) {
        self.select(list::step_group(&self.rows, self.selected, true), cx);
    }

    fn previous_section(&mut self, _: &PreviousSection, _: &mut Window, cx: &mut Context<Self>) {
        self.select(list::step_group(&self.rows, self.selected, false), cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, false, window, cx);
    }

    fn confirm_beside(&mut self, _: &ConfirmBeside, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, true, window, cx);
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<impl IntoElement + use<>> {
        range
            .filter_map(|at| {
                let row = *self.rows.get(at)?;
                Some(match row {
                    Row::Header(group) => self.render_header(at, group, cx),
                    Row::Hit(group, hit) => {
                        let hit = self.groups.get(group)?.hits.get(hit)?;
                        self.render_hit(at, hit, cx)
                    }
                    Row::More(group) => self.render_more(at, group, cx),
                })
            })
            .collect()
    }

    fn render_header(&self, at: usize, group: usize, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let Some(group) = self.groups.get(group) else {
            return div().into_any_element();
        };
        ListRow::new(("go-to-header", at))
            .size(FieldSize::Medium)
            .w_full()
            .passive()
            .icon(group.section.icon())
            .label(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(group.section.title().to_uppercase()),
            )
            .trailing(CountBadge::new(group.total))
            .into_any_element()
    }

    fn render_hit(&self, at: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let foreground = theme.popover_foreground;
        let label = if hit.category {
            label_text(&hit.label, &hit.label_ranges, cx)
        } else {
            highlighted(&hit.label, &hit.label_ranges, cx)
        };
        let mut row = ListRow::new(("go-to-hit", at))
            .size(FieldSize::Medium)
            .w_full()
            .selected(at == self.selected)
            .icon(hit.icon)
            .label(div().text_color(foreground).child(label))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_at(at, false, window, cx);
            }));
        if !hit.detail.is_empty() {
            row = row
                .detail(highlighted(&hit.detail, &hit.detail_ranges, cx))
                .detail_end();
        }
        if let Some(keys) = &hit.keys {
            row = row.trailing(vireo_ui::Shortcut::new(keys).small());
        }
        row.into_any_element()
    }

    fn render_more(&self, at: usize, group: usize, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let hidden = self.groups.get(group).map_or(0, |group| group.total);
        ListRow::new(("go-to-more", at))
            .size(FieldSize::Medium)
            .w_full()
            .selected(at == self.selected)
            .icon(IconName::ChevronsUpDown)
            .label(
                div()
                    .text_color(theme.muted_foreground)
                    .child(format!("Show all ({hidden})")),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_at(at, false, window, cx);
            }))
            .into_any_element()
    }

    /// Whether the files for what is typed are still being searched.
    fn searching(&self, query: &Query<'_>) -> bool {
        let (file, _) = split_jump(query.text);
        query.mode == Mode::All && !file.trim().is_empty() && file.trim() != self.files.text
    }

    /// What stands in place of a list with nothing in it; nothing while the
    /// answer is on its way.
    fn empty_text(&self, query: &Query<'_>) -> &'static str {
        match query.mode {
            Mode::Line if self.sources.editing.is_none() => "Open a file to go to a line",
            Mode::Line => "Type a line number, or line:column",
            Mode::Commands => "No matching commands",
            Mode::Symbols if self.sources.symbols.is_empty() => "No symbols in this file",
            Mode::Workspace if !self.sources.workspace => "No language server is running",
            Mode::Workspace if query.text.trim().is_empty() => "Type the name of a symbol",
            Mode::Workspace if self.looking() => "Searching…",
            Mode::Symbols | Mode::Workspace => "No matching symbols",
            Mode::Help => "",
            Mode::All if self.searching(query) => "",
            Mode::All if query.text.trim().is_empty() => {
                "Type to search files, symbols and commands"
            }
            Mode::All => "No matching files, symbols or commands",
        }
    }
}

/// The text with the characters at `ranges` set apart, as a match is.
fn highlighted(text: &str, ranges: &[Range<usize>], cx: &App) -> StyledText {
    let theme = cx.theme();
    let matched = HighlightStyle {
        color: Some(theme.primary),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    StyledText::new(text.to_owned()).with_highlights(
        ranges
            .iter()
            .map(|range| (range.clone(), matched))
            .collect::<Vec<_>>(),
    )
}

/// The hit that goes to the line `text` names, in the file being edited.
fn parse_line(text: &str, editing: Option<&str>) -> Option<Hit> {
    let name = editing?;
    let jump = super::query::parse_jump(text)?;
    let place = match jump.column {
        0 => format!("line {}", jump.line + 1),
        column => format!("line {}, column {}", jump.line + 1, column + 1),
    };
    Some(Hit::new(
        Target::Line(jump),
        IconName::File,
        format!("Go to {place}"),
        name.to_owned(),
    ))
}

/// `hit` with the line to land on, when it opens a file.
fn with_jump(mut hit: Hit, jump: Option<Jump>) -> Hit {
    if let Target::File { jump: at, .. } = &mut hit.target {
        *at = jump;
    }
    hit
}

/// The best files for `query`, with how many matched.
fn rank(
    search: &Mutex<PathSearch>,
    query: &str,
    paths: &[Arc<str>],
    boosts: &[Boost],
    root: &std::path::Path,
) -> (Vec<Hit>, usize) {
    // A poisoned lock only means a ranking panicked midway; the search
    // starts from every path again when its last query is not a prefix of
    // the next, and a half-updated one never is, so it stays usable.
    let mut search = search.lock().unwrap_or_else(PoisonError::into_inner);
    let found = search.search(query, paths, boosts, FILE_LIMIT);
    let hits = found
        .iter()
        .map(|found| file_hit(root, &paths[found.index], &found.positions, None))
        .collect();
    (hits, search.matched())
}

impl Render for GoTo {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let typed = self.text(cx);
        let query = Query::parse(&typed);

        let input = palette_field("go-to", &self.input, true, INPUT_HEIGHT - 1.0);

        let body = if self.rows.is_empty() {
            div()
                .h(px(ROW_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .text_size(px(12.0))
                .text_color(muted)
                .child(self.empty_text(&query))
                .into_any_element()
        } else {
            let rows = self.rows.len().min(VISIBLE_ROWS);
            #[expect(clippy::cast_precision_loss, reason = "at most a dozen rows")]
            let height = rows as f32 * ROW_HEIGHT;
            uniform_list(
                "go-to-rows",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .h(px(height))
            .into_any_element()
        };

        v_flex()
            .key_context(KEY_CONTEXT)
            .on_action(cx.listener(Self::select_next))
            .on_action(cx.listener(Self::select_previous))
            .on_action(cx.listener(Self::select_next_page))
            .on_action(cx.listener(Self::select_previous_page))
            .on_action(cx.listener(Self::next_section))
            .on_action(cx.listener(Self::previous_section))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::confirm_beside))
            .on_action(cx.listener(Self::cancel))
            // A modal: clicks and the wheel never reach what it covers.
            .occlude()
            .w(px(WIDTH))
            .overflow_hidden()
            .rounded(px(8.0))
            .border_1()
            .border_color(border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .child(
                div()
                    .h(px(INPUT_HEIGHT))
                    .w_full()
                    .flex_none()
                    .border_b_1()
                    .border_color(border)
                    .child(input),
            )
            .child(div().w_full().p(px(LIST_INSET)).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_hit_names_the_line_and_the_file_it_is_in() {
        let hit = parse_line("42", Some("main.rs")).expect("a line");
        assert_eq!(hit.label, "Go to line 42");
        assert_eq!(hit.detail, "main.rs");
        assert_eq!(
            hit.target,
            Target::Line(Jump {
                line: 41,
                column: 0
            })
        );
        let hit = parse_line("7:3", Some("main.rs")).expect("a line");
        assert_eq!(hit.label, "Go to line 7, column 3");
    }

    #[test]
    fn there_is_no_line_to_go_to_without_a_file_or_a_number() {
        assert!(parse_line("42", None).is_none());
        assert!(parse_line("x", Some("main.rs")).is_none());
        assert!(parse_line("", Some("main.rs")).is_none());
    }

    #[test]
    fn the_typed_line_is_added_to_the_files_that_open() {
        let hit = file_hit(std::path::Path::new("p"), "a.rs", &[], None);
        let jump = Some(Jump { line: 4, column: 2 });
        let Target::File { jump: at, .. } = with_jump(hit, jump).target else {
            panic!("a file");
        };
        assert_eq!(at, jump);
    }
}
