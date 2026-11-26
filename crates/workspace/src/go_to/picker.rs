//! The picker itself: a query box over sections of hits that fill in as
//! their sources answer.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vireo_git::Branch;
use vireo_search::{Boost, PathSearch};
use vireo_ui::Shortcut;
use vireo_ui::form::FieldSize;
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, Render, ScrollStrategy, StatefulInteractiveElement as _, Styled,
    StyledText, Subscription, Task, UniformListScrollHandle, Window, actions, div, relative, rgb,
    uniform_list,
};
use vireo_ui::list::ListRow;
use vireo_ui::loading::Loading;

use super::assemble::{Inputs, assemble};
use super::entries::{CommandEntry, CommandId, SymbolEntry, WorkspaceEntry, habit_hits};
use super::files::{Folders, rank};
use super::ghost::ghost;
use super::habits::{Habits, Kind, Used};
use super::list::{self, Group, Hit, Key, Layout, Row, Section, Target};
use super::preview::Place;
use super::query::{Jump, Mode, Query, split_jump};
use super::tools::{answer_hits, answers, suggestion_hits, suggestions};
use crate::quick_input::palette_field;
use vireo_ui::zoom::zoomed;

mod strips;

use strips::{MODES_HEIGHT, TRY_HEIGHT};

const KEY_CONTEXT: &str = "GoTo";
const WIDTH: f32 = 640.0;
/// The share of the window the picker keeps to at most.
const NARROWEST_SHARE: f32 = 0.94;
/// The width of the picker from which its footer also lists the keys every
/// list answers to.
const FOOTER_ROOM: f32 = 520.0;
const INPUT_HEIGHT: f32 = 48.0;
const FOOTER_HEIGHT: f32 = 32.0;
const ROW_HEIGHT: f32 = FieldSize::Medium.height();
/// What the window keeps for itself above and below the list: the title bar,
/// the input, the footer and some air.
const CHROME: f32 = 190.0;
/// The fewest rows the list shows, however small the window.
const LEAST_ROWS: usize = 4;
// Inset of the list from the panel edge, so the selected row floats free of
// the border.
const LIST_INSET: f32 = 4.0;
const VISIBLE_ROWS: usize = 13;
const PAGE: isize = 10;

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
        ConfirmAlternative,
        Regenerate,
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
        KeyBinding::new("alt-enter", ConfirmAlternative, context),
        KeyBinding::new("ctrl-r", Regenerate, context),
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
    /// The selection came to rest on a place of the file being edited, or
    /// off every such place: the editor shows it without going there.
    Previewing(Option<Place>),
    /// A command or tool is about to be run, which counts towards what is
    /// offered first next time.
    Used(Used),
    /// The picker lost focus or was cancelled.
    Dismissed,
}

/// How a hit is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    /// Enter.
    Open,
    /// Ctrl+Enter: in another editor group.
    Beside,
    /// Alt+Enter: the other thing a hit can do, as typing the answer of a
    /// tool into the editor instead of copying it.
    Alternative,
}

/// What the picker lists, known when it opens.
pub(crate) struct Sources {
    /// The folders the paths belong to.
    pub folders: Folders,
    /// Every file of the folders, `/`-separated and sorted.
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
    /// What was run from the picker before, and the time now, in seconds since
    /// the Unix epoch, which it is ranked at.
    pub habits: Habits,
    pub now: u64,
    /// The branches of the repository, once read; empty outside one.
    pub branches: Vec<Branch>,
    /// Whether a language server can list the symbols of the workspace.
    pub workspace: bool,
    /// What the box starts with, such as a prefix.
    pub query: String,
    /// The text selected in the editor, which the tools work on.
    pub selection: Option<String>,
    /// Whether the picker is for choosing a file and nothing else: what is typed is always the
    /// name of a file, and the tools stay quiet.
    pub files_only: bool,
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
    /// What the palette's tools answer to what is typed, drawn once per
    /// change of the text so that a generated value stays what it was.
    tools: Vec<Hit>,
    /// The commands and tools run most, and lately, offered before anything
    /// is typed.
    frequent: Vec<Hit>,
    /// What the tools were asked before that starts with a word, best first,
    /// which the box suggests as it is typed again.
    asked_before: Vec<String>,
    /// Whether the user moved the selection since the query last changed;
    /// until then it follows the first hit.
    moved: bool,
    /// Set when Enter came before the files for what was typed did: the
    /// hit on top is chosen once they are listed, as it was asked to be.
    confirm_after: Option<Choice>,
    expanded: HashSet<Section>,
    /// The place the selection last told the editor to show.
    previewing: Option<Place>,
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
    /// What the box asks for: a file only when the picker is for choosing one.
    fn parse<'a>(&self, typed: &'a str) -> Query<'a> {
        if self.sources.files_only {
            Query::files(typed)
        } else {
            Query::parse(typed)
        }
    }

    /// Creates a picker over `sources`. The query input is not focused yet.
    pub(crate) fn new(sources: Sources, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let placeholder = if sources.files_only {
                "Choose a file to point at   add :line for a line"
            } else {
                "Search files, run a command, or try a tool: password 20, uuid, 15% of 80"
            };
            let mut state = InputState::new(window, cx).placeholder(placeholder);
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

        let frequent = habit_hits(&sources.commands, &sources.habits.ranked(sources.now));
        let asked_before = sources.habits.requests(sources.now);
        let mut this = Self {
            frequent,
            asked_before,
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
            tools: Vec::new(),
            moved: false,
            confirm_after: None,
            expanded: HashSet::new(),
            previewing: None,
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
        let query = self.parse(&typed);
        self.moved = false;
        // An Enter that waited for files is for the text it was pressed on.
        self.confirm_after = None;
        match query.mode {
            Mode::All => {
                let (file, jump) = split_jump(query.text);
                self.jump = jump;
                self.search_files(file.trim().to_owned(), window, cx);
            }
            Mode::Commands
            | Mode::Symbols
            | Mode::Workspace
            | Mode::Line
            | Mode::Tools
            | Mode::Help => {
                self.ranking = Task::ready(());
                self.files = Found::default();
                self.jump = None;
            }
        }
        self.run_tools(&query);
        self.sync_workspace(&query, cx);
        self.rebuild(cx);
    }

    /// Asks the palette's tools about what is typed, and which of them the
    /// word being typed starts. They are asked once for each change of the
    /// text, so that what they generate stays put while the files and
    /// symbols arrive around it.
    fn run_tools(&mut self, query: &Query<'_>) {
        let text = query.text.trim();
        let forced = match query.mode {
            Mode::All if !text.is_empty() && !self.sources.files_only => false,
            Mode::Tools if !text.is_empty() => true,
            _ => {
                self.tools.clear();
                return;
            }
        };
        let found = answers(text, self.sources.selection.as_deref(), forced);
        let fill = if forced { "= " } else { "" };
        let (habits, now) = (&self.sources.habits, self.sources.now);
        let standing = |name: &str| habits.score(Kind::Tool, name, now);
        self.tools = answer_hits(&found);
        self.tools
            .extend(suggestion_hits(&suggestions(text, &standing), text, fill));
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
        let folders = self.sources.folders.clone();
        self.ranking = cx.spawn_in(window, async move |this, cx| {
            let query = text.clone();
            let (hits, total) = cx
                .background_executor()
                .spawn(async move { rank(&search, &query, &paths, &boosts, &folders) })
                .await;
            this.update_in(cx, |this, window, cx| {
                this.files = Found { text, hits, total };
                this.rebuild(cx);
                if let Some(choice) = this.confirm_after.take() {
                    this.confirm_at(this.selected, choice, window, cx);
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

    /// The sections for what is typed now.
    fn assemble(&self, query: &Query<'_>) -> Vec<Group> {
        assemble(
            query,
            &Inputs {
                editing: self.sources.editing.as_deref(),
                recent: &self.sources.recent,
                files: &self.files.hits,
                files_total: self.files.total,
                jump: self.jump,
                commands: &self.sources.commands,
                frequent: &self.frequent,
                tools: &self.tools,
                symbols: &self.sources.symbols,
                branches: &self.sources.branches,
                workspace: &self.workspace.entries,
            },
        )
    }

    /// Lists the sections again, keeping the selection on what it rests on
    /// when the user moved it there.
    fn rebuild(&mut self, cx: &mut Context<Self>) {
        let typed = self.text(cx);
        let query = self.parse(&typed);
        self.groups = self.assemble(&query);
        self.rows = list::rows(&self.groups, &self.expanded, layout_of(&query));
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
        self.preview(cx);
        self.show_ghost(&query, cx);
        cx.notify();
    }

    /// Suggests in the box the rest of the command or tool that what is typed
    /// begins, the one the selection rests on first. Only what picks a kind
    /// of hit that can be typed is asked: files, symbols and lines are not
    /// completed.
    fn show_ghost(&self, query: &Query<'_>, cx: &mut Context<Self>) {
        let asked = matches!(query.mode, Mode::All | Mode::Commands | Mode::Tools);
        // Tools are not asked for in the commands.
        let tools = matches!(query.mode, Mode::All | Mode::Tools) && !self.sources.files_only;
        let asked_before: &[String] = if tools { &self.asked_before } else { &[] };
        let rest = asked
            .then(|| {
                let selected = match self.rows.get(self.selected) {
                    Some(&Row::Hit(group, hit)) => {
                        self.groups.get(group).and_then(|group| group.hits.get(hit))
                    }
                    _ => None,
                };
                let hits = self.groups.iter().flat_map(|group| &group.hits);
                ghost(query.text, asked_before, selected, hits)
            })
            .flatten();
        self.input
            .update(cx, |input, cx| input.set_ghost(rest.map(Into::into), cx));
    }

    /// Tells the editor which place the selection rests on, when that is not
    /// what it was told last. Nothing is computed that grows with the text:
    /// the place is a number the hit already holds.
    fn preview(&mut self, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        let place = match self.rows.get(self.selected) {
            Some(&Row::Hit(group, hit)) => self
                .groups
                .get(group)
                .and_then(|group| group.hits.get(hit))
                .and_then(|hit| Place::of(&hit.target)),
            _ => None,
        };
        if place != self.previewing {
            self.previewing = place;
            cx.emit(GoToEvent::Previewing(place));
        }
    }

    /// The place the editor was last told to show.
    pub(crate) fn place(&self) -> Option<Place> {
        self.previewing
    }

    /// Puts the selection on the symbol that starts at `offset`, when it is
    /// listed.
    pub(crate) fn start_on(&mut self, offset: usize, cx: &mut Context<Self>) {
        let key = Key::Hit(Section::Symbols, Target::Symbol(offset));
        let at = list::find(&self.rows, &self.groups, &key);
        self.select(at, cx);
    }

    fn select(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let Some(at) = at else {
            return;
        };
        self.selected = at;
        self.moved = true;
        self.key = list::key_of(&self.rows, &self.groups, at);
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        self.preview(cx);
        let typed = self.text(cx);
        self.show_ghost(&self.parse(&typed), cx);
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.select(list::step(&self.rows, self.selected, delta), cx);
    }

    /// Whether the hit the selection rests on is one a tool answered, which
    /// no file found later can outrank.
    fn on_tool(&self) -> bool {
        matches!(
            self.rows.get(self.selected),
            Some(&Row::Hit(group, _))
                if self.groups.get(group).is_some_and(|group| group.section == Section::Tools)
        )
    }

    /// Chooses the hit on line `at` as `choice` says, or shows the rest of
    /// its section.
    fn confirm_at(
        &mut self,
        at: usize,
        choice: Choice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        // The hit on top may not be the best one yet: wait for the files.
        if !self.moved && !self.on_tool() && self.searching(&self.parse(&self.text(cx))) {
            self.confirm_after = Some(choice);
            return;
        }
        match self.rows.get(at).copied() {
            Some(Row::Hit(group, hit)) => {
                let Some(hit) = self.groups.get(group).and_then(|group| group.hits.get(hit)) else {
                    return;
                };
                let target = match (&hit.target, choice) {
                    // Text is put in the box, not chosen: the picker stays open.
                    (Target::Fill(text), _) => {
                        let text = text.to_string();
                        self.fill(&text, window, cx);
                        return;
                    }
                    (Target::Answer { text, .. }, Choice::Alternative) => {
                        // Without an editor there is nowhere to type it.
                        if self.sources.editing.is_none() {
                            return;
                        }
                        Target::Insert(text.clone())
                    }
                    (target, _) => target.clone(),
                };
                let used = self.used(hit, cx);
                self.finished = true;
                if let Some(used) = used {
                    cx.emit(GoToEvent::Used(used));
                }
                cx.emit(GoToEvent::Chosen {
                    target,
                    beside: choice == Choice::Beside,
                });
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

    /// What choosing `hit` counts as a run of: a command, or a tool whose
    /// answer it is, asked as what is typed now.
    fn used(&self, hit: &Hit, cx: &App) -> Option<Used> {
        let (kind, name) = match &hit.target {
            Target::Command(CommandId::Builtin(label)) => (Kind::Command, (*label).to_owned()),
            Target::Command(CommandId::Extension(id)) => (Kind::Extension, id.clone()),
            Target::Answer { .. } => (Kind::Tool, hit.tool?.to_owned()),
            _ => return None,
        };
        let request = if kind == Kind::Tool {
            self.parse(&self.text(cx)).text.trim().to_owned()
        } else {
            String::new()
        };
        Some(Used {
            kind,
            name,
            request,
        })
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

    /// Tab completes the hit it rests on when the hit can be completed, as a
    /// tool is by its keyword, and moves on to the next section otherwise.
    fn next_section(&mut self, _: &NextSection, window: &mut Window, cx: &mut Context<Self>) {
        if self.complete_selected(window, cx) {
            return;
        }
        self.select(list::step_group(&self.rows, self.selected, true), cx);
    }

    /// Puts the completion of the selected hit in the box, if it has one.
    fn complete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(&Row::Hit(group, hit)) = self.rows.get(self.selected) else {
            return false;
        };
        let Some(text) = self
            .groups
            .get(group)
            .and_then(|group| group.hits.get(hit))
            .and_then(|hit| hit.complete.clone())
        else {
            return false;
        };
        self.fill(&text, window, cx);
        true
    }

    /// Replaces what is typed. Setting the text makes no change event of its
    /// own, so the box is read again.
    fn fill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_owned();
        self.input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.query_changed(window, cx);
    }

    fn previous_section(&mut self, _: &PreviousSection, _: &mut Window, cx: &mut Context<Self>) {
        self.select(list::step_group(&self.rows, self.selected, false), cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, Choice::Open, window, cx);
    }

    fn confirm_beside(&mut self, _: &ConfirmBeside, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_at(self.selected, Choice::Beside, window, cx);
    }

    fn confirm_alternative(
        &mut self,
        _: &ConfirmAlternative,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_at(self.selected, Choice::Alternative, window, cx);
    }

    /// Draws the answers of the tools again, for those that were drawn at
    /// random, keeping the selection on its line.
    fn regenerate(&mut self, _: &Regenerate, _: &mut Window, cx: &mut Context<Self>) {
        let drawn = self
            .tools
            .iter()
            .any(|hit| matches!(hit.target, Target::Answer { fresh: true, .. }));
        if !drawn {
            return;
        }
        let typed = self.text(cx);
        self.run_tools(&self.parse(&typed));
        let (at, moved) = (self.selected, self.moved);
        self.moved = false;
        self.rebuild(cx);
        self.select(Some(at.min(self.rows.len().saturating_sub(1))), cx);
        self.moved = moved;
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
                        self.render_hit(at, group, hit, cx)
                    }
                    Row::More(group) => self.render_more(at, group, cx),
                })
            })
            .collect()
    }

    /// The small title over a section. Every line of the list is as tall as a
    /// hit, so the title sits at the bottom of its line and the space above it
    /// divides the sections.
    fn render_header(&self, at: usize, group: usize, cx: &App) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let Some(group) = self.groups.get(group) else {
            return div().into_any_element();
        };
        let count = (group.section != Section::Tools).then(|| group.total.to_string());
        h_flex()
            .id(("go-to-header", at))
            .w_full()
            .h(zoomed(ROW_HEIGHT))
            .flex_none()
            .items_end()
            .justify_between()
            .px(zoomed(FieldSize::Medium.inset() + 2.0))
            .pb(zoomed(3.0))
            .text_size(zoomed(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .child(
                div()
                    .text_color(muted)
                    .child(group.section.title().to_uppercase()),
            )
            .children(count.map(|count| div().text_color(muted.opacity(0.7)).child(count)))
            .into_any_element()
    }

    fn render_hit(&self, at: usize, group: usize, hit: &Hit, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (foreground, muted, border) = (
            theme.popover_foreground,
            theme.muted_foreground,
            theme.border,
        );
        let code_font = theme.mono_font_family.clone();
        let mut label =
            h_flex()
                .text_color(foreground)
                .child(highlighted(&hit.label, &hit.label_ranges, cx));
        if hit.mono {
            label = label.font_family(code_font.clone());
        }
        // What could follow the label, drawn faint as a suggestion is.
        if let Some(ghost) = &hit.ghost {
            label = label.child(
                div()
                    .ml(zoomed(8.0))
                    .text_size(zoomed(11.5))
                    .text_color(muted.opacity(0.75))
                    .font_family(code_font.clone())
                    .child(ghost.clone()),
            );
        }
        let mut row = ListRow::new(("go-to-hit", at))
            .size(FieldSize::Medium)
            .w_full()
            .selected(at == self.selected)
            .label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_at(at, Choice::Open, window, cx);
            }));
        row = match (hit.swatch, hit.icon_on(cx)) {
            (Some(rgb), _) => row.field(swatch(rgb, border)),
            (None, Some(icon)) => row.file_icon(icon),
            // Rows without a picture keep their labels level with the ones
            // that have one.
            (None, None) if self.has_pictures(group) => row.blank_icon(),
            (None, None) => row,
        };
        if !hit.detail.is_empty() {
            let detail = highlighted(&hit.detail, &hit.detail_ranges, cx);
            row = if hit.mono_detail {
                row.detail(div().font_family(code_font).child(detail))
            } else {
                row.detail(detail)
            }
            .detail_end();
            // A long result is cut off before the name of what it is.
            if hit.mono {
                row = row.keep_detail();
            }
        }
        // A hit that can be completed says which key does it while it is the
        // one that would be.
        let completes = hit.complete.is_some() && at == self.selected;
        if hit.tag.is_some() || hit.keys.is_some() || completes {
            row = row.trailing(
                h_flex()
                    .gap(zoomed(8.0))
                    .items_center()
                    .children(
                        hit.tag
                            .clone()
                            .map(|tag| div().text_size(zoomed(11.5)).text_color(muted).child(tag)),
                    )
                    .children(hit.keys.as_ref().map(|keys| Shortcut::new(keys).small()))
                    .children(completes.then(|| Shortcut::new("Tab").small())),
            );
        }
        row.into_any_element()
    }

    /// Whether any hit of the group has a picture before its label.
    fn has_pictures(&self, group: usize) -> bool {
        self.groups
            .get(group)
            .is_some_and(|group| group.hits.iter().any(Hit::has_picture))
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
                    .child(format!("Show all {hidden}")),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.confirm_at(at, Choice::Open, window, cx);
            }))
            .into_any_element()
    }

    /// The keys that do something to the selected line, with what each does.
    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let hit = match self.rows.get(self.selected) {
            Some(&Row::Hit(group, hit)) => {
                self.groups.get(group).and_then(|group| group.hits.get(hit))
            }
            Some(Row::More(_)) => return vec![("Enter", "Show all")],
            _ => None,
        };
        let Some(hit) = hit else {
            return Vec::new();
        };
        match &hit.target {
            Target::File { .. } => vec![("Enter", "Open"), (BESIDE_KEYS, "To the side")],
            Target::Location { .. } => vec![("Enter", "Go to"), (BESIDE_KEYS, "To the side")],
            Target::Symbol(_) | Target::Line(_) => vec![("Enter", "Go to")],
            Target::Command(_) => vec![("Enter", "Run")],
            Target::Branch(_) => vec![("Enter", "Switch to")],
            Target::Fill(_) if hit.complete.is_some() => {
                vec![("Enter", "Try"), ("Tab", "Complete")]
            }
            Target::Fill(_) => vec![("Enter", "Use")],
            Target::Answer { fresh, .. } => {
                let mut hints = vec![("Enter", "Copy")];
                if self.sources.editing.is_some() {
                    hints.push(("Alt+Enter", "Insert"));
                }
                if *fresh {
                    hints.push(("Ctrl+R", "Another"));
                }
                hints
            }
            Target::Insert(_) => Vec::new(),
        }
    }

    /// The bar under the list: what the keys do for the selected line, and
    /// how many things matched.
    fn render_footer(&self, query: &Query<'_>, roomy: bool, cx: &App) -> Option<AnyElement> {
        if self.rows.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let matched: usize = self
            .groups
            .iter()
            .filter(|group| !group.hits.is_empty())
            .map(|group| group.total)
            .sum();
        let count = (!query.text.trim().is_empty() || query.mode != Mode::All).then(|| {
            let s = if matched == 1 { "" } else { "s" };
            format!("{matched} result{s}")
        });
        let hint = |keys: &'static str, what: &'static str| {
            h_flex()
                .flex_none()
                .gap(zoomed(6.0))
                .items_center()
                .child(Shortcut::new(keys).subtle())
                .child(what)
        };
        // A suggestion in the box is typed with Tab, unless the hit says it.
        let mut hints = self.hints();
        if self.input.read(cx).visible_ghost().is_some()
            && !hints.iter().any(|&(keys, _)| keys == "Tab")
        {
            hints.push(("Tab", "Complete"));
        }
        // What every list answers to, which a narrow window can do without.
        let always = roomy.then(|| {
            h_flex()
                .flex_none()
                .gap(zoomed(14.0))
                .child(hint("Up Down", "Navigate"))
                .child(hint("Esc", "Close"))
        });
        Some(
            h_flex()
                .w_full()
                .h(zoomed(FOOTER_HEIGHT))
                .flex_none()
                .px(zoomed(12.0))
                .gap(zoomed(14.0))
                .items_center()
                .border_t_1()
                .border_color(theme.border)
                .bg(theme.muted.opacity(0.4))
                .text_size(zoomed(11.5))
                .text_color(theme.muted_foreground)
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .gap(zoomed(14.0))
                        .children(hints.into_iter().map(|(keys, what)| hint(keys, what))),
                )
                .children(count.map(|count| div().flex_none().child(count)))
                .children(always)
                .into_any_element(),
        )
    }

    /// Whether the files for what is typed are still being searched.
    fn searching(&self, query: &Query<'_>) -> bool {
        let (file, _) = split_jump(query.text);
        query.mode == Mode::All && !file.trim().is_empty() && file.trim() != self.files.text
    }

    /// Whether the symbols of the workspace for what is typed are being asked of the language
    /// servers.
    fn is_waiting(&self, query: &Query<'_>) -> bool {
        query.mode == Mode::Workspace
            && self.sources.workspace
            && !query.text.trim().is_empty()
            && self.looking()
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
            Mode::Workspace if self.looking() => "",
            Mode::Symbols | Mode::Workspace => "No matching symbols",
            Mode::Tools => "Nothing to calculate, convert or generate from that",
            Mode::Help => "",
            Mode::All if self.searching(query) => "",
            Mode::All if self.sources.files_only && query.text.trim().is_empty() => {
                "Type the name of a file"
            }
            Mode::All if self.sources.files_only => "No matching files",
            Mode::All if query.text.trim().is_empty() => {
                "Type to search files, symbols and commands"
            }
            Mode::All => "No matching files, symbols or commands",
        }
    }
}

/// The keys that open a hit beside, as the keyboard names them.
const BESIDE_KEYS: &str = if cfg!(target_os = "macos") {
    "Cmd+Enter"
} else {
    "Ctrl+Enter"
};

/// A color shown where an icon would be.
fn swatch(color: [u8; 3], border: Hsla) -> impl IntoElement {
    let [red, green, blue] = color;
    let hex = (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue);
    div()
        .flex_none()
        .size(zoomed(15.0))
        .rounded(zoomed(4.0))
        .border_1()
        .border_color(border)
        .bg(rgb(hex))
}

/// How the sections for what is typed are laid out.
fn layout_of(query: &Query<'_>) -> Layout {
    match query.mode {
        Mode::All => Layout::Mixed,
        Mode::Symbols if query.symbol_search().1 => Layout::Grouped,
        Mode::Help => Layout::Grouped,
        Mode::Commands | Mode::Symbols | Mode::Workspace | Mode::Line | Mode::Tools => {
            Layout::Single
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

impl Render for GoTo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let (popover, text_color) = (theme.popover, theme.popover_foreground);
        let typed = self.text(cx);
        let query = Query::parse(&typed);

        let input = palette_field("go-to", &self.input, true, INPUT_HEIGHT - 1.0, 15.0);
        let zoom = zoomed(1.0).as_f32();
        // The picker is as wide as the window leaves it, up to its width.
        let panel = (window.viewport_size().width.as_f32() / zoom * NARROWEST_SHARE).min(WIDTH);
        let strips = !self.sources.files_only;
        let modes = strips.then(|| Self::render_modes(query.mode, panel, cx));
        let tries = (strips && query.mode == Mode::All && query.text.trim().is_empty())
            .then(|| Self::render_try(panel, cx));
        let chrome = CHROME
            + if modes.is_some() { MODES_HEIGHT } else { 0.0 }
            + if tries.is_some() { TRY_HEIGHT } else { 0.0 };
        // As many rows as the window leaves room for.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a count of rows that fit, clamped"
        )]
        let fit = ((((window.viewport_size().height.as_f32() / zoom - chrome) / ROW_HEIGHT)
            .floor()
            .max(0.0)) as usize)
            .clamp(LEAST_ROWS, VISIBLE_ROWS);

        let body = if self.rows.is_empty() && self.is_waiting(&query) {
            div()
                .h(zoomed(ROW_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .child(Loading::new("Searching symbols"))
                .into_any_element()
        } else if self.rows.is_empty() {
            div()
                .h(zoomed(ROW_HEIGHT))
                .px_2()
                .flex()
                .items_center()
                .text_size(zoomed(12.0))
                .text_color(muted)
                .child(self.empty_text(&query))
                .into_any_element()
        } else {
            let rows = self.rows.len().min(fit);
            #[expect(clippy::cast_precision_loss, reason = "at most a dozen rows")]
            let height = rows as f32 * ROW_HEIGHT;
            uniform_list(
                "go-to-rows",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .h(zoomed(height))
            .into_any_element()
        };
        let footer = self.render_footer(&query, panel >= FOOTER_ROOM, cx);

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
            .on_action(cx.listener(Self::confirm_alternative))
            .on_action(cx.listener(Self::regenerate))
            .on_action(cx.listener(Self::cancel))
            // A modal: clicks and the wheel never reach what it covers.
            .occlude()
            .w(zoomed(WIDTH))
            .max_w(relative(NARROWEST_SHARE))
            .overflow_hidden()
            .rounded(zoomed(10.0))
            .border_1()
            .border_color(border)
            .bg(popover)
            .text_color(text_color)
            .shadow_lg()
            .child(
                h_flex()
                    .h(zoomed(INPUT_HEIGHT))
                    .w_full()
                    .flex_none()
                    .border_b_1()
                    .border_color(border)
                    .child(div().flex_1().min_w_0().child(input)),
            )
            .children(modes)
            .children(tries)
            .child(div().w_full().p(zoomed(LIST_INSET)).child(body))
            .children(footer)
            .child(vireo_ui::occlusion::occluder(zoomed(10.0)))
    }
}
