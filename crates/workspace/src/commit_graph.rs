//! The Commits tab: the history of the repository as a graph.
//!
//! The history is read in pages, as the list is scrolled, from one `git log` that stays open
//! meanwhile ([`GraphWalk`]), and each page is laid out in lanes on the thread that reads it,
//! so scrolling never waits for git and a history of any length costs the same per frame. The
//! view keeps the commits and asks the workspace to do what changes the repository.

mod columns;
mod details;
mod lanes;
mod menu;
mod resize;
mod rows;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use vireo_git::{
    Change, CommitInfo, GitError, GraphCommit, GraphQuery, GraphRow, GraphScope, GraphWalk,
    LaneLayout, Repository, ResetMode,
};
use vireo_ui::ScrollGutter as _;
use vireo_ui::columns::Grab;
use vireo_ui::form::{FieldSize, IconButton, SearchField};
use vireo_ui::gpui;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::scroll::ScrollableElement as _;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    UniformListScrollHandle, Window, actions, div, relative, uniform_list,
};
use vireo_ui::list::{TabItem, TabShape};
use vireo_ui::loading::{Lead, SkeletonRows, Spinner};
use vireo_ui::zoom::{self, zoomed};
use vireo_ui::{Edge, ResizeHandle};

use self::lanes::{Lanes, SharedLanes};
use crate::view_state::{CommitColumn, CommitColumns, CommitPlace};

const KEY_CONTEXT: &str = "CommitGraph";

/// Commits read at a time.
const PAGE: usize = 500;
/// How near the end of what is loaded the list may scroll before the next page is read.
const PREFETCH: usize = 150;
/// The most commits a refresh reads again at once, so that the list stays where it was.
const REFRESH_LIMIT: usize = 5_000;
/// How long the filter waits for more typing before it asks git again.
const FILTER_DELAY: Duration = Duration::from_millis(250);

// The derive inside `actions!` expands to `gpui::...` paths.
actions!(
    commit_graph,
    [
        SelectNext,
        SelectPrevious,
        SelectPageDown,
        SelectPageUp,
        SelectFirst,
        SelectLast,
        FocusFilter,
        CopyHash,
        OpenDetails,
        CloseDetails
    ]
);

/// Registers the shortcuts of the Commits tab. Call once at startup.
pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("pagedown", SelectPageDown, context),
        KeyBinding::new("pageup", SelectPageUp, context),
        KeyBinding::new("home", SelectFirst, context),
        KeyBinding::new("end", SelectLast, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-f"
            } else {
                "ctrl-f"
            },
            FocusFilter,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            CopyHash,
            context,
        ),
        KeyBinding::new("enter", OpenDetails, context),
        KeyBinding::new("escape", CloseDetails, context),
    ]);
}

/// What a file of a commit is compared with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Base {
    /// The commit's first parent: what the commit changed.
    #[default]
    Parent,
    /// The working tree: what has changed since the commit.
    WorkingTree,
}

/// What the view asks the workspace to do to a commit, which changes the repository.
#[derive(Clone)]
pub(crate) enum CommitOperation {
    /// Check the commit out, leaving `HEAD` detached.
    Checkout(GraphCommit),
    /// Make a branch at the commit and switch to it.
    CreateBranch(GraphCommit),
    /// Tag the commit.
    CreateTag(GraphCommit),
    /// Apply the commit's change on top of `HEAD`.
    CherryPick(GraphCommit),
    /// Commit the opposite of the commit's change.
    Revert(GraphCommit),
    /// Move the current branch to the commit.
    Reset(GraphCommit, ResetMode),
}

/// What the view asks of the workspace.
pub(crate) enum CommitGraphEvent {
    /// Show the change a commit made to a file, or since.
    OpenFile {
        commit: Box<GraphCommit>,
        change: Change,
        /// The root of the repository the change is in.
        workdir: PathBuf,
        base: Base,
    },
    /// Do something to a commit.
    Do(CommitOperation),
    /// The pane of a commit's details was dragged to this height.
    Resized(f32),
    /// A column was resized, put away or brought back.
    ColumnsChanged(CommitColumns),
}

/// Where the reading of the history stands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Load {
    /// Nothing is being read.
    Idle,
    /// A page is being read.
    Reading,
    /// The folder is not in a git repository.
    NoRepository,
    /// Git could not read the history.
    Failed(String),
}

/// What the pane below the list shows about the selected commit.
enum Details {
    None,
    Loading,
    Ready(Box<Ready>),
    Failed(String),
}

/// A commit in full, with the files to show under it.
struct Ready {
    info: CommitInfo,
    /// The root of the repository, which the paths of the files start with.
    workdir: PathBuf,
    /// The files changed against the first parent, or against the working tree.
    files: Vec<Change>,
    base: Base,
}

/// The reading of one history: git, and the lanes laid out so far. Moves to the thread that
/// reads a page, and comes back with it.
struct Walker {
    walk: GraphWalk,
    layout: LaneLayout,
    /// Whether the commits are a filtered list, which has no lanes.
    bare: bool,
}

/// A page, and the reading it came from.
struct Page {
    commits: Vec<GraphCommit>,
    rows: Vec<GraphRow>,
    more: bool,
    walker: Walker,
}

impl Walker {
    /// Reads and lays out the next `limit` commits.
    fn read(mut self, limit: usize) -> Result<Page, GitError> {
        let page = self.walk.next_page(limit)?;
        let rows = page
            .commits
            .iter()
            .map(|commit| {
                if self.bare {
                    GraphRow::bare()
                } else {
                    self.layout.push(&commit.id, &commit.parents)
                }
            })
            .collect();
        Ok(Page {
            commits: page.commits,
            rows,
            more: page.more,
            walker: self,
        })
    }
}

/// The Commits tab.
pub(crate) struct CommitGraph {
    root: PathBuf,
    query: GraphQuery,
    commits: Vec<GraphCommit>,
    /// Where each loaded commit is, by id.
    index: HashMap<String, usize>,
    /// The lanes of the loaded commits, which the canvas over the list paints.
    lanes: SharedLanes,
    /// The reading in progress, parked here while no page is being read.
    walker: Option<Walker>,
    more: bool,
    load: Load,
    /// Bumped to drop what an older reading still delivers.
    generation: u64,
    /// The history as of the last reading; a different one means the graph is out of date.
    signature: Option<u64>,
    selected: Option<usize>,
    selected_id: Option<String>,
    /// A commit the list is to scroll to once it has been read.
    seeking: Option<String>,
    base: Base,
    details: Details,
    /// Whether the pane shows the selected commit; it can be put away with a commit selected.
    details_open: bool,
    details_height: f32,
    /// Whether the top edge of the pane is being dragged.
    resizing: bool,
    /// The widths of the columns after the message, and which are put away.
    columns: CommitColumns,
    /// The column whose divider is being dragged, and where the drag started.
    grab: Option<(CommitColumn, Grab)>,
    /// The width of the header as last drawn, which decides how many columns fit.
    header_width: Rc<Cell<f32>>,
    /// Where the list is to be left once the first page is read, after a restart of the app.
    restoring: Option<usize>,
    details_generation: u64,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    files_scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    load_task: Task<()>,
    details_task: Task<()>,
    filter_task: Task<()>,
    check_task: Task<()>,
    _filter_events: Subscription,
}

impl EventEmitter<CommitGraphEvent> for CommitGraph {}

impl Focusable for CommitGraph {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CommitGraph {
    /// The history of `root`, with the list left where `place` says, the details pane
    /// `details_height` tall and the columns as `columns` has them.
    pub(crate) fn new(
        root: PathBuf,
        place: CommitPlace,
        details_height: f32,
        columns: CommitColumns,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter commits"));
        let events =
            cx.subscribe_in(
                &filter,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => this.filter_typed(cx),
                    InputEvent::PressEnter { .. } => this.apply_filter(cx),
                    _ => {}
                },
            );
        let restoring = (place.top > 0 || place.selected.is_some()).then_some(place.top);
        let mut this = Self {
            root,
            query: GraphQuery::default(),
            commits: Vec::new(),
            index: HashMap::new(),
            lanes: Rc::new(RefCell::new(Lanes::default())),
            walker: None,
            more: false,
            load: Load::Idle,
            generation: 0,
            signature: None,
            selected: None,
            details_open: place.selected.is_some(),
            selected_id: place.selected,
            seeking: None,
            base: Base::Parent,
            details: Details::None,
            details_height,
            resizing: false,
            columns,
            grab: None,
            header_width: Rc::new(Cell::new(0.0)),
            restoring,
            details_generation: 0,
            filter,
            scroll: UniformListScrollHandle::new(),
            files_scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            load_task: Task::ready(()),
            details_task: Task::ready(()),
            filter_task: Task::ready(()),
            check_task: Task::ready(()),
            _filter_events: events,
        };
        // Reads as far as the list was scrolled, and a page more to scroll on into.
        this.restart(place.top.saturating_add(PAGE).min(REFRESH_LIMIT), cx);
        this
    }

    /// Shows the history of another folder.
    /// The folder whose repository the tab shows.
    pub(crate) fn root(&self) -> &std::path::Path {
        &self.root
    }

    pub(crate) fn set_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.root != root {
            self.root = root;
            self.selected = None;
            self.selected_id = None;
            self.details_open = false;
            self.details = Details::None;
            self.restart(PAGE, cx);
        }
    }

    /// Reads the history again from its start, keeping the selection and the place in the list
    /// where they still are.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let keep = self.commits.len().clamp(PAGE, REFRESH_LIMIT);
        self.restart(keep, cx);
    }

    /// Reads the history again when branches, tags or `HEAD` have moved since it was read.
    /// Cheap enough to ask after every change to the repository.
    pub(crate) fn check_for_changes(&mut self, cx: &mut Context<Self>) {
        if self.load == Load::Reading {
            return;
        }
        let (root, known) = (self.root.clone(), self.signature);
        self.check_task = cx.spawn(async move |this, cx| {
            let now = cx
                .background_spawn(async move {
                    open(&root).and_then(|repo| repo.history_signature()).ok()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if now.is_some() && now != known && this.load != Load::Reading {
                    this.reload(cx);
                }
            });
        });
    }

    /// Starts a new reading and shows its first `want` commits when they arrive; what is shown
    /// until then stays.
    fn restart(&mut self, want: usize, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.walker = None;
        self.load = Load::Reading;
        self.check_task = Task::ready(());
        let (root, query) = (self.root.clone(), self.query.clone());
        self.load_task = cx.spawn(async move |this, cx| {
            let started = cx
                .background_spawn(async move {
                    let repo = open(&root)?;
                    let signature = repo.history_signature()?;
                    let bare = query.is_filtered();
                    let walker = Walker {
                        walk: repo.graph_walk(&query)?,
                        layout: LaneLayout::new(),
                        bare,
                    };
                    Ok::<_, GitError>((signature, walker.read(want)?))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match started {
                    Ok((signature, page)) => {
                        this.signature = Some(signature);
                        this.replace_with(page, cx);
                    }
                    Err(err) => this.fail(&err, cx),
                }
            });
        });
        cx.notify();
    }

    /// Reads the next page, when there is one and none is being read.
    fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.more || self.load != Load::Idle {
            return;
        }
        let Some(walker) = self.walker.take() else {
            return;
        };
        self.load = Load::Reading;
        let generation = self.generation;
        self.load_task = cx.spawn(async move |this, cx| {
            let read = cx.background_spawn(async move { walker.read(PAGE) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match read {
                    Ok(page) => this.append(page, cx),
                    Err(err) => this.fail(&err, cx),
                }
            });
        });
        cx.notify();
    }

    /// Reads on while the list is scrolled near the end of what is loaded. Called as the rows
    /// are drawn, so the reading starts once the frame is done.
    fn read_ahead(&mut self, shown: &Range<usize>, cx: &mut Context<Self>) {
        if self.more && self.load == Load::Idle && shown.end + PREFETCH >= self.commits.len() {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, Self::load_more);
            });
        }
    }

    fn fail(&mut self, err: &GitError, cx: &mut Context<Self>) {
        self.load = match err {
            GitError::OutsideRepository(_) => Load::NoRepository,
            _ => Load::Failed(err.detail()),
        };
        self.more = false;
        cx.notify();
    }

    /// Takes the first page of a new reading in place of what is shown.
    fn replace_with(&mut self, page: Page, cx: &mut Context<Self>) {
        self.commits.clear();
        self.index.clear();
        self.lanes.borrow_mut().clear();
        self.append(page, cx);
        // The selected commit may have moved, or be gone.
        self.selected = self
            .selected_id
            .as_ref()
            .and_then(|id| self.index.get(id).copied());
        if let Some(top) = self.restoring.take() {
            self.restore_place(top);
        }
        if self.selected_id.is_some() {
            // What the commit changed may be different now, as against the working tree.
            self.show_details(true, cx);
        }
    }

    /// Scrolls the list to row `top`, after the app was started again. A commit that is not in
    /// what was read, as when the folder is another repository now, is let go.
    fn restore_place(&mut self, top: usize) {
        if self.selected.is_none() {
            self.selected_id = None;
            self.details_open = false;
            self.details = Details::None;
        }
        if let Some(last) = self.commits.len().checked_sub(1) {
            self.scroll
                .scroll_to_item(top.min(last), ScrollStrategy::Top);
        }
    }

    /// Where the list was left, to be kept for the next start.
    pub(crate) fn place(&self) -> CommitPlace {
        CommitPlace {
            selected: self.selected_id.clone().filter(|_| self.details_open),
            top: self.top_row(),
        }
    }

    /// What the filter box asks for, as it was applied to the list.
    pub(crate) fn filter_text(&self) -> &str {
        &self.query.filter
    }

    /// Leaves the list as `place` and `filter` say, as when the user goes back to the tab: the
    /// filter is applied, the commit selected with its details shown, and the list scrolled to
    /// the row that was at the top. Reads more of the history when the place lies beyond what is
    /// loaded.
    pub(crate) fn go_to(
        &mut self,
        place: &CommitPlace,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reselected = self.selected_id != place.selected;
        self.selected_id.clone_from(&place.selected);
        self.details_open = place.selected.is_some();
        if reselected {
            self.base = Base::Parent;
        }
        let filter_changed = filter != self.query.filter;
        if filter_changed {
            filter.clone_into(&mut self.query.filter);
            let text = filter.to_owned();
            self.filter
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        let loaded = place.top < self.commits.len()
            && place
                .selected
                .as_ref()
                .is_none_or(|id| self.index.contains_key(id));
        if filter_changed || !loaded {
            self.restoring = Some(place.top);
            self.restart(place.top.saturating_add(PAGE).min(REFRESH_LIMIT), cx);
            return;
        }
        self.selected = self
            .selected_id
            .as_ref()
            .and_then(|id| self.index.get(id).copied());
        if self.selected.is_some() {
            self.show_details(false, cx);
        } else {
            self.details = Details::None;
            self.details_generation += 1;
        }
        self.scroll
            .scroll_to_item(place.top.min(self.commits.len() - 1), ScrollStrategy::Top);
        cx.notify();
    }

    /// Shows the details of the commit `id`, scrolling to it only when it is not the selected
    /// one already, so that the list stays as the user left it.
    pub(crate) fn show_commit(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.selected_id.as_deref() == Some(id) {
            self.open_details(cx);
        } else {
            self.reveal(id, cx);
        }
    }

    /// The row at the top of the list; the one the list is about to scroll to, if any.
    fn top_row(&self) -> usize {
        let state = self.scroll.0.borrow();
        state.deferred_scroll_to_item.as_ref().map_or_else(
            || lanes::row_at(zoom::unscale(-state.base_handle.offset().y.as_f32())),
            |scroll| scroll.item_index,
        )
    }

    fn append(&mut self, page: Page, cx: &mut Context<Self>) {
        let Page {
            commits,
            rows,
            more,
            walker,
        } = page;
        let start = self.commits.len();
        for (at, commit) in commits.iter().enumerate() {
            self.index.insert(commit.id.clone(), start + at);
        }
        {
            let mut lanes = self.lanes.borrow_mut();
            let head = commits
                .iter()
                .position(|commit| commit.refs.iter().any(|r| r.current))
                .map(|at| start + at);
            lanes.head = lanes.head.or(head);
            lanes.extend(rows);
        }
        self.commits.extend(commits);
        self.walker = more.then_some(walker);
        self.more = more;
        self.load = Load::Idle;
        self.continue_seeking(cx);
        cx.notify();
    }

    // --- Selection -----------------------------------------------------------------------

    /// Selects the commit at `index`, which opens its details.
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(commit) = self.commits.get(index) else {
            return;
        };
        if self.selected != Some(index) {
            self.base = Base::Parent;
        }
        self.selected = Some(index);
        self.selected_id = Some(commit.id.clone());
        self.details_open = true;
        self.show_details(false, cx);
        cx.notify();
    }

    /// Selects the commit `by` rows from the selected one, and brings it into view.
    fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(target) = moved(self.selected, by, self.commits.len()) {
            self.select(target, cx);
            self.scroll.scroll_to_item(target, ScrollStrategy::Nearest);
        }
    }

    /// Selects the commit `id`, reading on through the history until it is found. Does nothing
    /// when the history ends before it.
    fn reveal(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(&at) = self.index.get(id) {
            self.select(at, cx);
            self.scroll.scroll_to_item(at, ScrollStrategy::Center);
        } else {
            self.seeking = Some(id.to_owned());
            self.load_more(cx);
        }
    }

    fn continue_seeking(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.seeking.clone() else {
            return;
        };
        if self.index.contains_key(&id) {
            self.seeking = None;
            self.reveal(&id, cx);
        } else if self.more {
            self.load_more(cx);
        } else {
            self.seeking = None;
        }
    }

    /// Puts the details away, keeping the commit selected; the selection goes with a second
    /// request.
    fn close_details(&mut self, cx: &mut Context<Self>) {
        if self.details_open {
            self.details_open = false;
        } else {
            self.selected = None;
            self.selected_id = None;
            self.details = Details::None;
            self.details_generation += 1;
        }
        cx.notify();
    }

    /// Brings the details of the selected commit back after they were put away.
    fn open_details(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_some() && !self.details_open {
            self.details_open = true;
            cx.notify();
        }
    }

    // --- Details -------------------------------------------------------------------------

    /// Reads the selected commit in full. What is shown stays until it is read when `keep`, as
    /// when the same commit is read again, and is replaced by a note otherwise.
    fn show_details(&mut self, keep: bool, cx: &mut Context<Self>) {
        self.details_generation += 1;
        let generation = self.details_generation;
        let Some(id) = self.selected_id.clone() else {
            self.details = Details::None;
            return;
        };
        if !(keep && matches!(self.details, Details::Ready(_))) {
            self.details = Details::Loading;
        }
        let (root, base) = (self.root.clone(), self.base);
        self.details_task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let repo = open(&root)?;
                    let info = repo.commit_info(&id)?;
                    let files = match base {
                        Base::Parent => info.files.clone(),
                        Base::WorkingTree => repo.changes_since(&id)?,
                    };
                    Ok::<_, GitError>(Ready {
                        info,
                        workdir: repo.workdir().to_path_buf(),
                        files,
                        base,
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.details_generation != generation {
                    return;
                }
                this.details = match read {
                    Ok(ready) => Details::Ready(Box::new(ready)),
                    Err(err) => Details::Failed(err.detail()),
                };
                cx.notify();
            });
        });
    }

    /// Compares the files of the selected commit with this `base`.
    fn compare(&mut self, base: Base, cx: &mut Context<Self>) {
        if self.base != base {
            self.base = base;
            self.show_details(false, cx);
            cx.notify();
        }
    }

    /// Shows what has changed since the commit at `index`, which is selected.
    fn compare_with_working_tree(&mut self, index: usize, cx: &mut Context<Self>) {
        self.select(index, cx);
        self.compare(Base::WorkingTree, cx);
    }

    // --- Filter --------------------------------------------------------------------------

    /// Asks git for the commits that match once typing has paused.
    fn filter_typed(&mut self, cx: &mut Context<Self>) {
        self.filter_task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FILTER_DELAY).await;
            let _ = this.update(cx, Self::apply_filter);
        });
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let text = self.filter.read(cx).value().trim().to_owned();
        if text != self.query.filter {
            self.query.filter = text;
            self.restart(PAGE, cx);
        }
    }

    fn set_scope(&mut self, scope: GraphScope, cx: &mut Context<Self>) {
        if self.query.scope != scope {
            self.query.scope = scope;
            self.restart(PAGE, cx);
        }
    }

    // --- Commands ------------------------------------------------------------------------

    fn selected_commit(&self) -> Option<&GraphCommit> {
        self.commits.get(self.selected?)
    }

    fn copy_hash(id: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(id.to_owned()));
    }

    /// Copies the whole message of a commit, reading it first when it is not at hand.
    fn copy_message(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        use vireo_ui::gpui::component::WindowExt as _;
        use vireo_ui::toast::Toast;
        let known = match &self.details {
            Details::Ready(ready) if ready.info.id == id => Some(ready.info.message.clone()),
            _ => None,
        };
        if let Some(message) = known {
            cx.write_to_clipboard(ClipboardItem::new_string(message));
            return;
        }
        let root = self.root.clone();
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_spawn(async move { open(&root)?.commit_info(&id) })
                .await;
            let _ = this.update_in(cx, |_, window, cx| match read {
                Ok(info) => cx.write_to_clipboard(ClipboardItem::new_string(info.message)),
                Err(err) => window.push_notification(
                    Toast::error(err.detail()).title("The message could not be read"),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn operate(operation: CommitOperation, cx: &mut Context<Self>) {
        cx.emit(CommitGraphEvent::Do(operation));
    }

    fn open_file(&mut self, change: Change, cx: &mut Context<Self>) {
        let (Some(commit), Details::Ready(ready)) =
            (self.selected_commit().cloned(), &self.details)
        else {
            return;
        };
        let (workdir, base) = (ready.workdir.clone(), ready.base);
        cx.emit(CommitGraphEvent::OpenFile {
            commit: Box::new(commit),
            change,
            workdir,
            base,
        });
    }
}

/// The index `by` places from `selected` among `len`, kept within them; the first for a list
/// with nothing selected yet. `None` for an empty list.
fn moved(selected: Option<usize>, by: isize, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    let Some(from) = selected else {
        return Some(if by < 0 { last } else { 0 });
    };
    Some(from.saturating_add_signed(by).min(last))
}

/// Opens the repository of `root`.
fn open(root: &std::path::Path) -> Result<Repository, GitError> {
    crate::scm_panel::open(root)
}

impl CommitGraph {
    /// The bar above the list: the filter, which branches to show, and a refresh.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (border, background, muted) = (theme.border, theme.background, theme.muted_foreground);
        let scope = self.query.scope;
        let pill = |id: &'static str, label: &'static str, shown: GraphScope| {
            TabItem::new(id)
                .shape(TabShape::Pill)
                .label(label)
                .selected(scope == shown)
                .on_click(cx.listener(move |this, _, _, cx| this.set_scope(shown, cx)))
        };
        h_flex()
            .flex_none()
            .h(zoomed(44.0))
            .px_3()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .bg(background)
            .child(
                div().flex_1().max_w(zoomed(420.0)).child(
                    SearchField::new("commit-filter", &self.filter)
                        .size(FieldSize::Small)
                        .w_full(),
                ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(pill(
                        "commit-scope-all",
                        "All branches",
                        GraphScope::AllBranches,
                    ))
                    .child(pill(
                        "commit-scope-current",
                        "Current branch",
                        GraphScope::CurrentBranch,
                    )),
            )
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap_1p5()
                    .text_size(zoomed(12.0))
                    .text_color(muted)
                    .when(self.load == Load::Reading, |el| {
                        el.child(Spinner::new().size(12.0).color(muted))
                    })
                    .child(self.progress()),
            )
            .child(
                IconButton::new("commit-refresh", IconName::RefreshCw)
                    .size(FieldSize::Small)
                    .tooltip("Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
            )
    }

    /// How much of the history is loaded: `500+ commits` while there is more to read.
    fn progress(&self) -> SharedString {
        let count = self.commits.len();
        let more = if self.more { "+" } else { "" };
        let noun = if count == 1 && !self.more {
            "commit"
        } else {
            "commits"
        };
        match self.load {
            Load::Reading if count == 0 => "Reading".into(),
            _ => format!("{count}{more} {noun}").into(),
        }
    }

    /// Rows of commits in the shape of the history, while its first page is read.
    fn render_reading() -> AnyElement {
        div()
            .flex_1()
            .overflow_hidden()
            .pt_1()
            // The message column, which is the widest; the others are short.
            .child(
                div()
                    .w(relative(0.68))
                    .child(SkeletonRows::new(24).lead(Lead::Dot).row_height(28.0)),
            )
            .into_any_element()
    }

    /// What stands where the list would: why there is none.
    fn render_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let text: SharedString = match &self.load {
            Load::NoRepository => "This folder is not in a git repository.".into(),
            Load::Failed(error) => format!("The history could not be read.\n{error}").into(),
            Load::Reading if self.commits.is_empty() => return Some(Self::render_reading()),
            _ if self.commits.is_empty() && self.query.is_filtered() => {
                "No commit matches the filter.".into()
            }
            _ if self.commits.is_empty() => "This repository has no commits yet.".into(),
            _ => return None,
        };
        let color = if matches!(self.load, Load::Failed(_)) {
            theme.danger
        } else {
            theme.muted_foreground
        };
        Some(
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .text_size(zoomed(13.0))
                .text_color(color)
                .child(text)
                .into_any_element(),
        )
    }
}

impl Render for CommitGraph {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let list = match self.render_note(cx) {
            Some(note) => note,
            None => self.render_list(cx).into_any_element(),
        };
        let details = self.details_open.then(|| self.render_details(window, cx));
        v_flex()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectPageDown, _, cx| this.move_selection(12, cx)))
            .on_action(cx.listener(|this, _: &SelectPageUp, _, cx| this.move_selection(-12, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                this.select(0, cx);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                // The end of a long history is not loaded: the last loaded commit is the nearest.
                if let Some(last) = this.commits.len().checked_sub(1) {
                    this.select(last, cx);
                    this.scroll.scroll_to_item(last, ScrollStrategy::Bottom);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusFilter, window, cx| {
                let filter = this.filter.clone();
                filter.update(cx, |state, cx| state.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &CopyHash, _, cx| {
                if let Some(id) = this.selected_commit().map(|commit| commit.id.clone()) {
                    Self::copy_hash(&id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenDetails, _, cx| this.open_details(cx)))
            .on_action(cx.listener(|this, _: &CloseDetails, _, cx| this.close_details(cx)))
            .relative()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_toolbar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_columns(cx))
                    .child(div().relative().flex_1().min_h_0().child(list)),
            )
            .children(details)
            .when(self.resizing, |el| {
                el.child(Self::follow_details_edge(cx))
                    .child(ResizeHandle::overlay(Edge::Top))
            })
            .when(self.grab.is_some(), |el| {
                el.child(Self::follow_divider(cx))
                    .child(ResizeHandle::overlay(Edge::Left))
            })
    }
}

impl CommitGraph {
    /// The list, with the lanes drawn over it.
    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = self.lanes.borrow().column_width();
        let colors = Self::lane_colors(cx);
        let list = uniform_list(
            "commit-rows",
            self.commits.len(),
            cx.processor(|this, range: Range<usize>, window, cx| {
                this.read_ahead(&range, cx);
                this.render_rows(range, window, cx)
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .relative()
            .size_full()
            .scroll_gutter()
            .child(list)
            .child(lanes::overlay(
                self.lanes.clone(),
                self.scroll.clone(),
                colors,
                rows::row_inset(),
                width,
            ))
            .vertical_scrollbar(&self.scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selection_moves_within_the_list() {
        assert_eq!(moved(Some(3), 1, 10), Some(4));
        assert_eq!(moved(Some(3), -1, 10), Some(2));
        assert_eq!(moved(Some(0), -1, 10), Some(0));
        assert_eq!(moved(Some(9), 1, 10), Some(9));
        assert_eq!(moved(Some(8), 12, 10), Some(9));
        assert_eq!(moved(Some(2), -12, 10), Some(0));
    }

    #[test]
    fn with_nothing_selected_down_starts_at_the_top_and_up_at_the_bottom() {
        assert_eq!(moved(None, 1, 10), Some(0));
        assert_eq!(moved(None, -1, 10), Some(9));
        assert_eq!(moved(None, 12, 3), Some(0));
    }

    #[test]
    fn an_empty_list_has_nothing_to_select() {
        assert_eq!(moved(None, 1, 0), None);
        assert_eq!(moved(Some(0), 1, 0), None);
    }
}
