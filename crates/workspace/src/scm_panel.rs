//! Source control in the sidebar: the commit message, and staged and
//! unstaged changes with buttons to stage, unstage and discard them.
//!
//! Every git call runs on a background thread; the panel shows the result
//! and asks the workspace to refresh the tree colors and gutters after.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_git::{Change, Changes, FileChange, GitError, Repository};
use vireo_ui::confirm::{Prompt, confirm};
use vireo_ui::form::{CheckField, FieldSize, IconButton, TextArea};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window, div, px, uniform_list,
};
use vireo_ui::list::{CountBadge, ListRow, StatusItem};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::tip;

use crate::actions::{CheckoutBranch, GitPublish, GitPush, GitSync};
use crate::branch_summary::{self, BranchSummary};
use crate::file_icons;
use crate::{local_history, settings};

mod merge;
mod stashes;

pub(crate) use stashes::StashRequest;
use stashes::{StashRow, Stashes};

/// How far a file's row is set in under the header of its section.
const FILE_INDENT: f32 = 12.0;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Conflicts,
    Staged,
    Unstaged,
}

enum Row {
    Header(Section, usize),
    File(Section, usize),
    /// Muted text in place of a list that is empty.
    Note(&'static str),
    Stash(StashRow),
}

pub(crate) struct ScmPanel {
    root: Option<PathBuf>,
    changes: Changes,
    /// The conflicts left in each conflicted file, as saved.
    markers: HashMap<PathBuf, usize>,
    message: Entity<TextareaState>,
    amend: bool,
    busy: bool,
    /// The checked out branch and how it stands against its upstream.
    branch: Option<BranchSummary>,
    /// Why the last operation failed.
    error: Option<String>,
    /// Why the changes could not be read.
    read_error: Option<String>,
    /// The stashes, and the section that lists them.
    stashes: Stashes,
    rows: Vec<Row>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    read_task: Task<()>,
    operation: Task<()>,
    _subscription: Subscription,
}

impl EventEmitter<ScmEvent> for ScmPanel {}

impl Focusable for ScmPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.message.focus_handle(cx)
    }
}

impl ScmPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message (Ctrl+Enter to commit)")
                .auto_grow(2, 8)
        });
        let subscription = cx.subscribe_in(
            &message,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.commit(AfterCommit::Nothing, window, cx);
                }
            },
        );
        Self {
            root: None,
            changes: Changes::default(),
            markers: HashMap::new(),
            message,
            amend: false,
            busy: false,
            branch: None,
            error: None,
            read_error: None,
            stashes: Stashes::new(window, cx),
            rows: Vec::new(),
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            read_task: Task::ready(()),
            operation: Task::ready(()),
            _subscription: subscription,
        }
    }

    /// Shows the repository of `root`, or nothing for `None`.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.changes = Changes::default();
        self.markers.clear();
        self.stashes.set(Vec::new());
        self.error = None;
        self.rebuild_rows();
        self.refresh(cx);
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
                    Ok::<_, GitError>((changes, repo.stashes().unwrap_or_default(), markers))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok((changes, stashes, markers)) => {
                        this.changes = changes;
                        this.markers = markers;
                        this.stashes.set(stashes);
                        this.read_error = None;
                    }
                    Err(err) => {
                        this.changes = Changes::default();
                        this.markers.clear();
                        this.stashes.set(Vec::new());
                        this.read_error = Some(err.to_string());
                    }
                }
                this.rebuild_rows();
                cx.notify();
            });
        });
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        for (section, list) in [
            (Section::Conflicts, &self.changes.conflicted),
            (Section::Staged, &self.changes.staged),
            (Section::Unstaged, &self.changes.unstaged),
        ] {
            if list.is_empty() {
                continue;
            }
            rows.push(Row::Header(section, list.len()));
            rows.extend((0..list.len()).map(|index| Row::File(section, index)));
        }
        if rows.is_empty() && self.read_error.is_none() {
            rows.push(Row::Note("No changes."));
        }
        rows.extend(self.stashes.rows());
        self.rows = rows;
    }

    fn list(&self, section: Section) -> &[Change] {
        match section {
            Section::Conflicts => &self.changes.conflicted,
            Section::Staged => &self.changes.staged,
            Section::Unstaged => &self.changes.unstaged,
        }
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
                    let limits = local_history::limits(&settings::local_history_settings(cx));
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
        if message.trim().is_empty() {
            self.error = Some("Write a commit message first.".to_owned());
            cx.notify();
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
        range
            .filter_map(|index| match self.rows.get(index)? {
                Row::Header(section, count) => {
                    Some(self.render_header(index, *section, *count, cx))
                }
                Row::File(section, file) => {
                    let change = self.list(*section).get(*file)?.clone();
                    Some(self.render_file(index, *section, &change, cx))
                }
                Row::Note(text) => Some(render_note(index, text, cx)),
                Row::Stash(row) => self.render_stash_row(index, row, cx),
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
        let theme = cx.theme().clone();
        let title = match section {
            Section::Conflicts => "Merge Changes",
            Section::Staged => "Staged Changes",
            Section::Unstaged => "Changes",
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
            Section::Unstaged => {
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
        ListRow::new(("scm-header", index))
            .w_full()
            .passive()
            .label(section_title(title, &theme))
            .actions(actions)
            .trailing(CountBadge::new(count))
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
        let open_file = (!deleted && section != Section::Conflicts).then(|| {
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
            Section::Unstaged => {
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

    fn render_file(
        &self,
        index: usize,
        section: Section,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let (letter, color) = letter_and_color(&change.kind, &theme);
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
        let deleted = change.kind == FileChange::Deleted;
        let open_path = change.path.clone();
        let row = ListRow::new(("scm-file", index))
            .w_full()
            .indent(FILE_INDENT);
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
            div()
                .w(px(12.0))
                .text_size(px(11.0))
                .text_color(color)
                .child(letter)
                .into_any_element()
        };
        row.label(
            div()
                .when(deleted, vireo_ui::gpui::Styled::line_through)
                .child(name),
        )
        .detail(dir)
        .trailing(trailing)
        .actions(self.file_actions(section, change, cx))
        .clickable(!deleted)
        .when(!deleted, |row| {
            row.on_click(cx.listener(move |_, _, _, cx| {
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

/// The small capitals over a section of the panel.
fn section_title(title: &str, theme: &vireo_ui::gpui::component::Theme) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted_foreground)
        .child(title.to_uppercase())
}

/// A line of muted text where a list would be.
fn render_note(index: usize, text: &'static str, cx: &mut Context<ScmPanel>) -> AnyElement {
    ListRow::new(("scm-note", index))
        .w_full()
        .passive()
        .label(
            div()
                .text_size(px(12.5))
                .text_color(cx.theme().muted_foreground)
                .child(text),
        )
        .into_any_element()
}

fn row_button(id: &'static str, icon: IconName, tip: &'static str) -> IconButton {
    IconButton::new(id, icon).row().tooltip(tip)
}

impl ScmPanel {
    /// The commit button, with an arrow that opens the ways to commit and then push or sync.
    fn render_commit_button(
        &self,
        label: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let (background, foreground) = (theme.primary, theme.primary_foreground);
        let (busy, amend) = (self.busy, self.amend);
        // Without changes there is nothing to commit, unless rewording the last commit.
        let empty = !amend && self.changes.staged.is_empty() && self.changes.unstaged.is_empty();
        let panel = cx.entity().downgrade();
        let lighten = foreground.opacity(0.14);
        let part = move |id: &'static str| {
            div()
                .id(id)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .when(!empty, |el| {
                    el.cursor_pointer().hover(move |style| style.bg(lighten))
                })
        };
        h_flex()
            .h(px(28.0))
            .rounded(px(4.0))
            .bg(background)
            .text_color(foreground)
            .when(busy || empty, |el| el.opacity(0.5))
            .child(
                part("scm-commit")
                    .flex_1()
                    .rounded_tl(px(4.0))
                    .rounded_bl(px(4.0))
                    .child(label)
                    .when(!empty, |el| {
                        el.on_click(cx.listener(|this, _, window, cx| {
                            this.commit(AfterCommit::Nothing, window, cx);
                        }))
                    }),
            )
            .child(div().w(px(1.0)).h(px(14.0)).bg(foreground.opacity(0.35)))
            .child(
                tip::attach(
                    part("scm-commit-more")
                        .w(px(26.0))
                        .rounded_tr(px(4.0))
                        .rounded_br(px(4.0))
                        .child(Icon::new(IconName::ChevronDown).with_size(px(14.0))),
                    &ElementId::from("scm-commit-more"),
                    "More Commit Actions",
                    window,
                    cx,
                )
                .dropdown_menu(move |_, _| {
                    let item = |label, icon, after| {
                        MenuItem::new(label)
                            .icon(icon)
                            .on_view(&panel, move |this, window, cx| {
                                this.commit(after, window, cx);
                            })
                    };
                    // Amending rewrites a commit that may be published already, which a plain
                    // push refuses.
                    Menu::new()
                        .item(item("Commit", IconName::Check, AfterCommit::Nothing).disabled(empty))
                        .item(
                            item("Commit & Push", IconName::ArrowUp, AfterCommit::Push)
                                .disabled(amend || empty),
                        )
                        .item(
                            item("Commit & Sync", IconName::RefreshCw, AfterCommit::Sync)
                                .disabled(amend || empty),
                        )
                }),
            )
    }

    /// The branch, and the button that synchronizes it.
    fn render_branch_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let branch = self.branch.clone()?;
        let theme = cx.theme();
        let (muted, border) = (theme.muted_foreground, theme.sidebar_border);
        let sync = branch.can_sync.then(|| {
            let publish = branch.upstream.is_none();
            StatusItem::new("scm-sync")
                .chip()
                .child(branch_summary::sync_icon(&branch, px(13.0), muted))
                .children(branch_summary::counts(&branch, muted))
                .tooltip(branch.tooltip())
                .on_click(move |_, window, cx| {
                    let action: Box<dyn Action> = if publish {
                        Box::new(GitPublish)
                    } else {
                        Box::new(GitSync)
                    };
                    window.dispatch_action(action, cx);
                })
        });
        Some(
            h_flex()
                .h(px(32.0))
                .flex_none()
                .px_2()
                .gap_1()
                .border_b_1()
                .border_color(border)
                .text_size(px(12.0))
                .text_color(muted)
                .child(
                    StatusItem::new("scm-branch")
                        .chip()
                        .min_w_0()
                        .icon(IconName::GitBranch)
                        .child(div().min_w_0().truncate().child(branch.name.clone()))
                        .tooltip("Checkout to…")
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(CheckoutBranch), cx);
                        }),
                )
                .child(div().flex_1())
                .child(
                    IconButton::new("scm-commit-graph", IconName::GitGraph)
                        .row()
                        .tooltip("Show Commit Graph")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(ScmEvent::ShowCommitGraph))),
                )
                .children(sync),
        )
    }

    /// The commit message, the commit button and the amend switch.
    fn render_commit_box(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let staged = self.changes.staged.len();
        let label: SharedString = match (self.amend, staged) {
            (true, _) => "Commit (Amend)".into(),
            (false, 0) => "Commit All".into(),
            (false, _) => "Commit".into(),
        };
        let checked = self.amend;

        v_flex()
            .p_2()
            .gap_2()
            .child(TextArea::new("scm-message", &self.message))
            .child(self.render_commit_button(label, window, cx))
            .child(
                CheckField::new("scm-amend", checked)
                    .label("Amend the last commit")
                    .size(FieldSize::Small)
                    .on_change(cx.listener(|this, _: &bool, window, cx| {
                        this.toggle_amend(window, cx);
                    })),
            )
            .when_some(
                self.error.clone().or_else(|| self.read_error.clone()),
                |el, error| {
                    el.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(theme.danger)
                            .child(error),
                    )
                },
            )
    }
}

impl Render for ScmPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.root.is_none() {
            return v_flex()
                .p_3()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child("Open a folder in a git repository to see its changes.")
                .into_any_element();
        }
        let list = uniform_list(
            "scm-rows",
            self.rows.len(),
            cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
        )
        .track_scroll(&self.scroll)
        .flex_1();
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(px(13.0))
            .children(self.render_branch_bar(cx))
            .child(self.render_commit_box(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .px_1()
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
        Section::Unstaged => ScmEvent::OpenChanges {
            path,
            staged: false,
        },
    }
}
