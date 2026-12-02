//! Source control in the sidebar: the branch and how it stands against its upstream, the commit
//! message, and staged, unstaged and untracked changes with buttons to stage, unstage and discard
//! them. Where there is nothing to show, it says why and what to do, in a line.
//!
//! Every git call runs on a background thread; the panel shows the result
//! and asks the workspace to refresh the tree colors and gutters after.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_git::{Change, Changes, FileChange, GitError, HeadCommit, Repository, Stash};
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::form::IconButton;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, UniformListScrollHandle,
    Window, div, uniform_list,
};
use vireo_ui::list::{Guides, ListRow, TREE_GROUP};
use vireo_ui::loading::SkeletonRows;
use vireo_ui::scrolled;
use vireo_ui::sidebar::{self, SectionHeader, controls};
use vireo_ui::tool_strip::Tool;

use crate::actions::{GitPush, GitSync};
use crate::branch_summary::BranchSummary;
use crate::file_icons;
use crate::tree_guides::{self, INDENT};
use crate::{local_history, settings};

mod branch_bar;
mod composer;
mod merge;
mod message;
mod picked;
mod stashes;
mod states;

use message::Counts;
use picked::Pick;
pub(crate) use stashes::StashRequest;
use stashes::{StashRow, Stashes};
use vireo_ui::zoom::zoomed;

/// What the panel asks of the workspace.
pub(crate) enum ScmEvent {
    /// Open a changed file.
    OpenFile(PathBuf),
    /// Compare a changed file with what it was: staged changes with the
    /// last commit, others with what is staged.
    OpenChanges { path: PathBuf, staged: bool },
    /// The repository changed: refresh what shows its state.
    Changed,
    /// Do something with the stashes.
    Stash(StashRequest),
    /// Show the history of the repository as a graph.
    ShowCommitGraph,
}

/// What follows a successful commit.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterCommit {
    Nothing,
    Push,
    Sync,
}

impl AfterCommit {
    /// Hands the follow-up to the workspace, which asks to publish a branch that has no upstream.
    fn run(self, window: &mut Window, cx: &mut App) {
        let action: Box<dyn Action> = match self {
            Self::Nothing => return,
            Self::Push => Box::new(GitPush),
            Self::Sync => Box::new(GitSync),
        };
        window.dispatch_action(action, cx);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Section {
    Conflicts,
    Staged,
    Unstaged,
    /// Files git has not seen yet, listed apart from the changes to the ones it has.
    Untracked,
}

enum Row {
    Header(Section, usize),
    File(Section, usize),
    Stash(StashRow),
}

/// The sections of changes, from the top of the panel.
const SECTIONS: [Section; 4] = [
    Section::Conflicts,
    Section::Staged,
    Section::Unstaged,
    Section::Untracked,
];

/// What one read of the repository found.
struct Read {
    changes: Changes,
    markers: HashMap<PathBuf, usize>,
    stashes: Vec<Stash>,
    head: Option<HeadCommit>,
}

/// What the panel has read of the repository.
enum Load {
    /// Nothing yet: the first read is running.
    Pending,
    Ready,
    /// The folder is under no repository, which can be created.
    NoRepository,
    /// The repository could not be read, for the reason given.
    Failed(String),
}

/// Whether git runs a repository's hooks and the programs its configuration names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hooks {
    Run,
    /// The folder is restricted: git runs without them.
    Off,
}

pub(crate) struct ScmPanel {
    root: Option<PathBuf>,
    /// How much of what a discard throws away is kept, as the window's
    /// settings say; `None` while local history is off.
    history: Option<local_history::Limits>,
    /// The changes to tracked files; the untracked ones are in [`Self::untracked`].
    changes: Changes,
    untracked: Vec<Change>,
    /// How many files stand against the next commit, worked out when the changes were read.
    counts: Counts,
    load: Load,
    /// The conflicts left in each conflicted file, as saved.
    markers: HashMap<PathBuf, usize>,
    message: Entity<TextareaState>,
    /// What the empty message box says, which is shorter in a narrow sidebar.
    placeholder: String,
    amend: bool,
    busy: bool,
    /// Whether git runs the repository's hooks and the programs its configuration names, which a
    /// restricted folder does not.
    hooks: Hooks,
    /// The checked out branch and how it stands against its upstream.
    branch: Option<BranchSummary>,
    /// The last commit, which a clean working tree shows.
    head: Option<HeadCommit>,
    /// The sections folded away.
    collapsed: HashSet<Section>,
    /// Whether the panel is one of several, which keeps what it says of a folder with no
    /// repository to a line.
    compact: bool,
    /// Why the last operation failed.
    error: Option<String>,
    /// The stashes, and the section that lists them.
    stashes: Stashes,
    rows: Vec<Row>,
    /// The file or stash last clicked, and where its row is among [`Self::rows`].
    picked: Option<Pick>,
    picked_row: Option<usize>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    read_task: Task<()>,
    operation: Task<()>,
    _subscription: Subscription,
}

impl EventEmitter<ScmEvent> for ScmPanel {}

impl Section {
    /// The name the sections folded away are kept by.
    fn name(self) -> &'static str {
        match self {
            Self::Conflicts => "conflicts",
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
            Self::Untracked => "untracked",
        }
    }
}

/// The tools over the changes, for the sidebar's header: reading them again
/// and opening the history of the repository.
pub(crate) fn tools(panel: &Entity<ScmPanel>) -> Vec<Tool> {
    vec![
        Tool::new("scm-refresh", IconName::RefreshCw, "Refresh Changes")
            .on_view(panel, |this, _, cx| this.refresh(cx)),
        Tool::new("scm-graph", IconName::GitGraph, "Show Commit Graph")
            .on_view(panel, |_, _, cx| cx.emit(ScmEvent::ShowCommitGraph)),
    ]
}

impl Focusable for ScmPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.message.focus_handle(cx)
    }
}

impl ScmPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(composer::message_placeholder(false))
                .auto_grow(1, 8)
        });
        let subscription = cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter {
                    secondary: true, ..
                } => this.commit(AfterCommit::Nothing, window, cx),
                // The subject length and the button follow what is typed.
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        Self {
            root: None,
            history: local_history::limits(&settings::settings(cx).local_history),
            changes: Changes::default(),
            untracked: Vec::new(),
            counts: Counts::default(),
            load: Load::Pending,
            markers: HashMap::new(),
            message,
            placeholder: composer::message_placeholder(false),
            amend: false,
            busy: false,
            hooks: Hooks::Run,
            branch: None,
            head: None,
            collapsed: HashSet::new(),
            compact: false,
            error: None,
            stashes: Stashes::new(window, cx),
            rows: Vec::new(),
            picked: None,
            picked_row: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            read_task: Task::ready(()),
            operation: Task::ready(()),
            _subscription: subscription,
        }
    }

    /// Keeps what a discard throws away within `limits`.
    pub(crate) fn set_history(&mut self, limits: Option<local_history::Limits>) {
        self.history = limits;
    }

    /// Says whether the folder is restricted, for the line in the commit box that tells git runs
    /// without the repository's hooks.
    pub(crate) fn set_restricted(&mut self, restricted: bool, cx: &mut Context<Self>) {
        let hooks = if restricted { Hooks::Off } else { Hooks::Run };
        if self.hooks != hooks {
            self.hooks = hooks;
            cx.notify();
        }
    }

    /// Shows the repository of `root`, or nothing for `None`.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.changes = Changes::default();
        self.untracked.clear();
        self.head = None;
        self.load = Load::Pending;
        self.markers.clear();
        self.stashes.set(Vec::new());
        self.error = None;
        self.rebuild_rows();
        self.refresh(cx);
    }

    /// Has the panel keep to a line what it says of a folder with no repository, as it does
    /// when it shares the sidebar with the panels of other folders.
    pub(crate) fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.compact != compact {
            self.compact = compact;
            cx.notify();
        }
    }

    /// Whether the folder is under a repository, or it is not known yet; a folder that is
    /// not has only a card that offers to create one.
    pub(crate) fn has_repository(&self) -> bool {
        !matches!(self.load, Load::NoRepository)
    }

    /// Shows the branch and its sync button above the changes.
    pub(crate) fn set_branch(&mut self, branch: Option<BranchSummary>, cx: &mut Context<Self>) {
        if self.branch != branch {
            self.branch = branch;
            cx.notify();
        }
    }

    /// Reads the changes again.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            cx.notify();
            return;
        };
        self.read_task = cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async move {
                    let repo = open(&root)?;
                    let changes = repo.changes()?;
                    let markers = merge::count_all(&changes.conflicted);
                    // A repository that cannot list stashes still has changes to show.
                    Ok::<_, GitError>(Read {
                        changes,
                        markers,
                        stashes: repo.stashes().unwrap_or_default(),
                        head: repo.head_commit(),
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(read) => {
                        let (tracked, untracked) = message::split_untracked(read.changes.unstaged);
                        this.changes = Changes {
                            unstaged: tracked,
                            ..read.changes
                        };
                        this.untracked = untracked;
                        this.markers = read.markers;
                        this.stashes.set(read.stashes);
                        this.head = read.head;
                        this.load = Load::Ready;
                    }
                    Err(err) => {
                        this.changes = Changes::default();
                        this.untracked.clear();
                        this.markers.clear();
                        this.stashes.set(Vec::new());
                        this.head = None;
                        this.load = match err {
                            GitError::OutsideRepository(_) => Load::NoRepository,
                            err => Load::Failed(err.to_string()),
                        };
                    }
                }
                this.rebuild_rows();
                cx.notify();
            });
        });
    }

    fn rebuild_rows(&mut self) {
        self.counts = Counts::of(
            &self.changes.staged,
            &self.changes.unstaged,
            &self.untracked,
        );
        let mut rows = change_rows(
            SECTIONS.map(|section| (section, self.list(section).len())),
            &self.collapsed,
        );
        rows.extend(self.stashes.rows());
        self.rows = rows;
        self.find_picked();
    }

    fn list(&self, section: Section) -> &[Change] {
        match section {
            Section::Conflicts => &self.changes.conflicted,
            Section::Staged => &self.changes.staged,
            Section::Unstaged => &self.changes.unstaged,
            Section::Untracked => &self.untracked,
        }
    }

    /// Whether the repository is read and has nothing to commit.
    fn is_clean(&self) -> bool {
        matches!(self.load, Load::Ready) && !self.has_changes()
    }

    /// Whether any file differs from the last commit.
    fn has_changes(&self) -> bool {
        SECTIONS
            .iter()
            .any(|section| !self.list(*section).is_empty())
    }

    /// The names of the sections folded away, in order.
    pub(crate) fn folded_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.collapsed.iter().map(|s| s.name().to_owned()).collect();
        names.sort_unstable();
        names
    }

    /// Folds away the sections `names` name, and unfolds the others.
    pub(crate) fn fold_names(&mut self, names: &[String], cx: &mut Context<Self>) {
        self.collapsed = SECTIONS
            .into_iter()
            .filter(|section| names.iter().any(|name| name == section.name()))
            .collect();
        self.rebuild_rows();
        cx.notify();
    }

    /// Folds a section away, or unfolds it.
    fn toggle_section(&mut self, section: Section, cx: &mut Context<Self>) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
        self.rebuild_rows();
        cx.notify();
    }

    /// Runs a git operation in the background, then refreshes; `then`
    /// runs only when it succeeded. Operations run one at a time, since
    /// git locks the index while it works.
    fn run(
        &mut self,
        operation: impl FnOnce(&Repository) -> Result<(), GitError> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        self.operation = cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { open(&root).and_then(|repo| operation(&repo)) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(()) => then(this, window, cx),
                    Err(err) => this.error = Some(err.to_string()),
                }
                this.refresh(cx);
                cx.emit(ScmEvent::Changed);
            });
        });
    }

    fn stage(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.run(move |repo| repo.stage(&paths), |_, _, _| {}, window, cx);
    }

    fn unstage(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.run(move |repo| repo.unstage(&paths), |_, _, _| {}, window, cx);
    }

    /// Discards unstaged changes after asking: they cannot be recovered.
    fn discard(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let what = match paths.as_slice() {
            [path] => format!(
                "Discard the changes in {}?",
                path.file_name().map_or_else(
                    || path.display().to_string(),
                    |name| name.to_string_lossy().into_owned()
                )
            ),
            paths => format!("Discard the changes in {} files?", paths.len()),
        };
        let answer = confirm(
            window,
            cx,
            Prompt::new(what)
                .message("Untracked files are deleted. You can't undo this action.")
                .destructive()
                .primary("Discard"),
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await.accepted() {
                let _ = this.update_in(cx, |this, window, cx| {
                    let limits = this.history;
                    this.run(
                        move |repo| {
                            // What is discarded is on no branch, so it is kept first.
                            if let Some(limits) = limits {
                                local_history::keep_changed(repo, &paths, limits);
                            }
                            repo.discard(&paths)
                        },
                        |_, _, _| {},
                        window,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    fn commit(&mut self, after: AfterCommit, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.message.read(cx).value().to_string();
        if let Some(blocker) = message::blocker(self.busy, self.amend, self.has_changes(), &message)
        {
            // A running operation is shown on the button, which waits for it.
            if blocker != message::Blocker::Busy {
                self.error = Some(blocker.reason().to_owned());
                cx.notify();
            }
            return;
        }
        let amend = self.amend;
        // Committing with nothing staged commits everything, as is common.
        let stage_all = self.changes.staged.is_empty() && !amend;
        // The message stays until the commit lands, so a failure (no
        // identity, a hook refusing it) loses nothing.
        self.run(
            move |repo| {
                if stage_all {
                    repo.stage_all()?;
                }
                repo.commit(&message, amend).map(|_| ())
            },
            move |this, window, cx| {
                this.amend = false;
                this.message
                    .update(cx, |state, cx| state.set_value("", window, cx));
                after.run(window, cx);
            },
            window,
            cx,
        );
    }

    /// Makes a repository of the folder, then reads it.
    fn initialize(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        self.operation = cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { Repository::init(&root).map(|_| ()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if let Err(err) = result {
                    this.error = Some(err.detail());
                }
                this.refresh(cx);
                cx.emit(ScmEvent::Changed);
            });
        });
    }

    fn toggle_amend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.amend = !self.amend;
        // Amending starts from the last message, as in other tools.
        if self.amend
            && self.message.read(cx).value().trim().is_empty()
            && let Some(root) = self.root.clone()
        {
            let message = self.message.clone();
            cx.spawn_in(window, async move |_, cx| {
                let last = cx
                    .background_spawn(async move { open(&root).ok()?.last_commit_message() })
                    .await;
                if let Some(last) = last {
                    let _ = message.update_in(cx, |state, window, cx| {
                        state.set_value(last.trim_end().to_owned(), window, cx);
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn render_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scope = self.guide_scope(range.end, cx);
        range
            .filter_map(|index| {
                let line = self.rows.get(index)?;
                let guides = tree_guides::guides(index, line.depth(), scope.as_ref(), cx);
                match line {
                    Row::Header(section, count) => {
                        Some(self.render_header(index, *section, *count, cx))
                    }
                    Row::File(section, file) => {
                        let change = self.list(*section).get(*file)?.clone();
                        Some(self.render_file(index, *section, &change, guides, cx))
                    }
                    Row::Stash(row) => self.render_stash_row(index, row, guides, cx),
                }
            })
            .collect()
    }

    fn render_header(
        &self,
        index: usize,
        section: Section,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match section {
            Section::Conflicts => "Merge changes",
            Section::Staged => "Staged changes",
            Section::Unstaged => "Changes",
            Section::Untracked => "Untracked",
        };
        let paths: Vec<PathBuf> = self.list(section).iter().map(|c| c.path.clone()).collect();
        let actions = match section {
            Section::Staged => vec![
                row_button("unstage-all", IconName::Minus, "Unstage All").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.run(Repository::unstage_all, |_, _, _| {}, window, cx);
                    },
                )),
            ],
            Section::Unstaged | Section::Untracked => {
                let discard = paths.clone();
                vec![
                    row_button("discard-all", IconName::Undo2, "Discard All Changes").on_click(
                        cx.listener(move |_, _, window, cx| {
                            Self::discard(discard.clone(), window, cx);
                        }),
                    ),
                    row_button("stage-all", IconName::Plus, "Stage All Changes").on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.stage(paths.clone(), window, cx);
                        }),
                    ),
                ]
            }
            Section::Conflicts => self.merge_header_actions(cx),
        };
        SectionHeader::new(("scm-header", index), title)
            .open(!self.collapsed.contains(&section))
            .count(count)
            .actions(actions)
            .on_toggle(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx)))
            .into_any_element()
    }

    /// The buttons shown on a file row while hovered.
    fn file_actions(
        &self,
        section: Section,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> Vec<IconButton> {
        let path = change.path.clone();
        let deleted = change.kind == FileChange::Deleted;
        let file_path = path.clone();
        // The row opens the file's changes when clicked; the button for the file itself gives
        // way, in a narrow sidebar, to the ones that act on the change.
        let open_file = (!deleted && section != Section::Conflicts && !sidebar::is_narrow(cx))
            .then(|| {
                row_button("open-file", IconName::FileText, "Open File").on_click(
                    cx.listener(move |_, _, _, cx| cx.emit(ScmEvent::OpenFile(file_path.clone()))),
                )
            });
        let mut actions: Vec<IconButton> = match section {
            Section::Staged => {
                let mut paths = vec![path.clone()];
                if let FileChange::Renamed { from } = &change.kind {
                    paths.push(from.clone());
                }
                vec![
                    row_button("unstage", IconName::Minus, "Unstage Changes").on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.unstage(paths.clone(), window, cx);
                        }),
                    ),
                ]
            }
            Section::Unstaged | Section::Untracked => {
                let discard = path.clone();
                vec![
                    row_button("discard", IconName::Undo2, "Discard Changes").on_click(
                        cx.listener(move |_, _, window, cx| {
                            Self::discard(vec![discard.clone()], window, cx);
                        }),
                    ),
                    row_button("stage", IconName::Plus, "Stage Changes").on_click(cx.listener(
                        move |this, _, window, cx| this.stage(vec![path.clone()], window, cx),
                    )),
                ]
            }
            Section::Conflicts => self.merge_file_actions(change, cx),
        };
        actions.splice(0..0, open_file);
        actions
    }

    /// The name of a changed file, and the folder it is in below the root; empty at the root,
    /// where there is nothing to say.
    fn file_name_and_dir(&self, change: &Change) -> (String, String) {
        let name = change.path.file_name().map_or_else(
            || change.path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let dir = self
            .root
            .as_ref()
            .and_then(|root| change.path.parent()?.strip_prefix(root).ok())
            .map(|dir| dir.display().to_string())
            .unwrap_or_default();
        (name, dir)
    }

    fn render_file(
        &self,
        index: usize,
        section: Section,
        change: &Change,
        guides: Option<Guides>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (letter, color) = letter_and_color(&change.kind, &theme);
        let (name, dir) = self.file_name_and_dir(change);
        let deleted = change.kind == FileChange::Deleted;
        let open_path = change.path.clone();
        let pick = Pick::File(section, change.path.clone());
        let row = ListRow::new(("scm-file", index))
            .w_full()
            .indent(INDENT)
            .selected(self.is_picked(index))
            .when_some(guides, ListRow::guides);
        // A conflicted file has its own icon, so it stands out from the changes below it.
        let row = if section == Section::Conflicts {
            row.icon(IconName::GitMergeConflict)
                .icon_color(theme.warning)
        } else {
            row.file_icon(file_icons::of_name(&name, IconName::FileText, cx))
        };
        let trailing = if section == Section::Conflicts {
            self.merge_trailing(change, cx)
        } else {
            status_glyph(letter, color).into_any_element()
        };
        row.label(
            div()
                .when(deleted, vireo_ui::gpui::Styled::line_through)
                .child(name),
        )
        .when(!dir.is_empty() && !sidebar::is_narrow(cx), |row| {
            row.detail(dir)
        })
        .trailing(trailing)
        .actions(self.file_actions(section, change, cx))
        .clickable(!deleted)
        .when(!deleted, |row| {
            row.on_click(cx.listener(move |this, _, _, cx| {
                this.pick(pick.clone(), cx);
                cx.emit(open_event(section, open_path.clone()));
            }))
        })
        .into_any_element()
    }
}

pub(crate) fn open(root: &Path) -> Result<Repository, GitError> {
    Repository::discover(root)?.ok_or_else(|| GitError::OutsideRepository(root.to_path_buf()))
}

pub(crate) fn letter_and_color(
    kind: &FileChange,
    theme: &vireo_ui::gpui::component::Theme,
) -> (&'static str, Hsla) {
    let color = match kind {
        FileChange::Added | FileChange::Untracked => theme.success,
        FileChange::Modified | FileChange::TypeChange => theme.warning,
        FileChange::Deleted => theme.danger,
        FileChange::Renamed { .. } => theme.info,
    };
    (status_letter(kind), color)
}

/// The letter that tells what happened to a file, as the panel and the pickers show it.
pub(crate) fn status_letter(kind: &FileChange) -> &'static str {
    match kind {
        FileChange::Added => "A",
        FileChange::Untracked => "U",
        FileChange::Modified | FileChange::TypeChange => "M",
        FileChange::Deleted => "D",
        FileChange::Renamed { .. } => "R",
    }
}

/// The letter that tells what happened to a file, in its color and without a tile around it.
fn status_glyph(letter: &'static str, color: Hsla) -> impl IntoElement {
    div()
        .flex_none()
        .w(zoomed(12.0))
        .text_center()
        .text_size(zoomed(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(letter)
}

fn row_button(id: &'static str, icon: IconName, tip: &'static str) -> IconButton {
    IconButton::new(id, icon).row().tooltip(tip)
}

impl Render for ScmPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.root.is_none() {
            return Self::render_no_folder().into_any_element();
        }
        self.fit_placeholder(window, cx);
        if matches!(self.load, Load::NoRepository) {
            return self.render_no_repository(cx);
        }
        let list = scrolled(
            uniform_list(
                "scm-rows",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .px_1(),
            &self.scroll,
        )
        .group(TREE_GROUP)
        .flex_1();
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(zoomed(13.0))
            .child(
                controls()
                    .children(self.render_branch_bar(cx))
                    .child(self.render_commit_box(cx)),
            )
            .children(self.is_clean().then(|| self.render_clean(cx)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when(matches!(self.load, Load::Pending), |el| {
                        // The first read of the repository: the files are coming.
                        el.child(SkeletonRows::new(7).row_height(22.0).px_1())
                    })
                    .child(list),
            )
            .into_any_element()
    }
}

/// What clicking a file opens: its changes, or for a conflict the file,
/// which is resolved in the editor.
fn open_event(section: Section, path: PathBuf) -> ScmEvent {
    match section {
        Section::Conflicts => ScmEvent::OpenFile(path),
        Section::Staged => ScmEvent::OpenChanges { path, staged: true },
        Section::Unstaged | Section::Untracked => ScmEvent::OpenChanges {
            path,
            staged: false,
        },
    }
}

/// The rows of the sections that have files: a header, and the files unless it is folded away.
fn change_rows(counts: [(Section, usize); 4], collapsed: &HashSet<Section>) -> Vec<Row> {
    let mut rows = Vec::new();
    for (section, count) in counts {
        if count == 0 {
            continue;
        }
        rows.push(Row::Header(section, count));
        if !collapsed.contains(&section) {
            rows.extend((0..count).map(|index| Row::File(section, index)));
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sections_have_names_of_their_own_to_be_folded_by() {
        let names: HashSet<&str> = SECTIONS.iter().map(|section| section.name()).collect();
        assert_eq!(names.len(), SECTIONS.len());
        assert!(names.iter().all(|name| !name.is_empty()));
    }

    /// The rows as short words: `H3` is a header over 3 files, `f` a file.
    fn shape(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Header(section, count) => format!("{section:?}:{count}"),
                Row::File(_, index) => format!("f{index}"),
                Row::Stash(_) => "stash".to_owned(),
            })
            .collect()
    }

    fn counts(
        conflicts: usize,
        staged: usize,
        unstaged: usize,
        untracked: usize,
    ) -> [(Section, usize); 4] {
        [
            (Section::Conflicts, conflicts),
            (Section::Staged, staged),
            (Section::Unstaged, unstaged),
            (Section::Untracked, untracked),
        ]
    }

    #[test]
    fn sections_without_files_have_no_header() {
        let rows = change_rows(counts(0, 2, 0, 1), &HashSet::new());
        assert_eq!(shape(&rows), ["Staged:2", "f0", "f1", "Untracked:1", "f0"]);
        assert!(change_rows(counts(0, 0, 0, 0), &HashSet::new()).is_empty());
    }

    #[test]
    fn a_folded_section_keeps_only_its_header() {
        let collapsed = HashSet::from([Section::Staged]);
        let rows = change_rows(counts(1, 2, 1, 0), &collapsed);
        assert_eq!(
            shape(&rows),
            ["Conflicts:1", "f0", "Staged:2", "Unstaged:1", "f0"]
        );
    }

    #[test]
    fn the_sections_follow_the_order_of_the_panel() {
        let order: Vec<Section> = SECTIONS.to_vec();
        assert_eq!(
            order,
            [
                Section::Conflicts,
                Section::Staged,
                Section::Unstaged,
                Section::Untracked
            ]
        );
    }

    #[test]
    fn a_file_is_told_from_its_kind() {
        assert_eq!(status_letter(&FileChange::Untracked), "U");
        assert_eq!(status_letter(&FileChange::TypeChange), "M");
        assert_eq!(
            status_letter(&FileChange::Renamed {
                from: PathBuf::from("a")
            }),
            "R"
        );
    }
}
