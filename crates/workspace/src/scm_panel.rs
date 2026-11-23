//! Source control in the sidebar: the commit message, and staged and
//! unstaged changes with buttons to stage, unstage and discard them.
//!
//! Every git call runs on a background thread; the panel shows the result
//! and asks the workspace to refresh the tree colors and gutters after.

use std::ops::Range;
use std::path::{Path, PathBuf};

use vireo_git::{Change, Changes, FileChange, GitError, Repository};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, Textarea, TextareaState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PromptLevel, Render, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window, div, px, uniform_list,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};

use crate::actions::{CheckoutBranch, GitPublish, GitPush, GitSync};
use crate::branch_summary::{self, BranchSummary};

const ROW_HEIGHT: f32 = 22.0;
const GROUP: &str = "scm-row";

/// What the panel asks of the workspace.
pub(crate) enum ScmEvent {
    /// Open a changed file.
    OpenFile(PathBuf),
    /// Compare a changed file with what it was: staged changes with the
    /// last commit, others with what is staged.
    OpenChanges { path: PathBuf, staged: bool },
    /// The repository changed: refresh what shows its state.
    Changed,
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
}

pub(crate) struct ScmPanel {
    root: Option<PathBuf>,
    changes: Changes,
    message: Entity<TextareaState>,
    amend: bool,
    busy: bool,
    /// The checked out branch and how it stands against its upstream.
    branch: Option<BranchSummary>,
    /// Why the last operation failed.
    error: Option<String>,
    /// Why the changes could not be read.
    read_error: Option<String>,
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
            message,
            amend: false,
            busy: false,
            branch: None,
            error: None,
            read_error: None,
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
                .background_spawn(async move { open(&root).and_then(|repo| repo.changes()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(changes) => {
                        this.changes = changes;
                        this.read_error = None;
                    }
                    Err(err) => {
                        this.changes = Changes::default();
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
        let answer = window.prompt(
            PromptLevel::Warning,
            &what,
            Some("Untracked files are deleted. You can't undo this action."),
            &["Discard", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if matches!(answer.await, Ok(0)) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.run(move |repo| repo.discard(&paths), |_, _, _| {}, window, cx);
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
            Section::Conflicts => "Merge Conflicts",
            Section::Staged => "Staged Changes",
            Section::Unstaged => "Changes",
        };
        let paths: Vec<PathBuf> = self.list(section).iter().map(|c| c.path.clone()).collect();
        let actions = match section {
            Section::Staged => vec![
                row_button("unstage-all", IconName::Minus, "Unstage All", cx).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.run(Repository::unstage_all, |_, _, _| {}, window, cx);
                    }),
                ),
            ],
            Section::Unstaged => {
                let discard = paths.clone();
                vec![
                    row_button("discard-all", IconName::Undo2, "Discard All Changes", cx).on_click(
                        cx.listener(move |_, _, window, cx| {
                            Self::discard(discard.clone(), window, cx);
                        }),
                    ),
                    row_button("stage-all", IconName::Plus, "Stage All Changes", cx).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.stage(paths.clone(), window, cx);
                        }),
                    ),
                ]
            }
            Section::Conflicts => vec![
                row_button("stage-conflicts", IconName::Plus, "Mark Resolved", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.stage(paths.clone(), window, cx)),
                ),
            ],
        };
        h_flex()
            .id(("scm-header", index))
            .w_full()
            .group(GROUP)
            .h(px(ROW_HEIGHT))
            .px_2()
            .gap_1()
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(div().flex_1().child(title.to_uppercase()))
            .child(
                h_flex()
                    .invisible()
                    .group_hover(GROUP, vireo_ui::gpui::Styled::visible)
                    .children(actions),
            )
            .child(
                div()
                    .px_1p5()
                    .rounded(px(8.0))
                    .bg(theme.secondary)
                    .child(count.to_string()),
            )
            .into_any_element()
    }

    /// The buttons shown on a file row while hovered.
    fn file_actions(
        section: Section,
        change: &Change,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let path = change.path.clone();
        let deleted = change.kind == FileChange::Deleted;
        let file_path = path.clone();
        let open_file = (!deleted && section != Section::Conflicts).then(|| {
            row_button("open-file", IconName::FileText, "Open File", cx).on_click(
                cx.listener(move |_, _, _, cx| cx.emit(ScmEvent::OpenFile(file_path.clone()))),
            )
        });
        let mut actions: Vec<Stateful<Div>> = match section {
            Section::Staged => {
                let mut paths = vec![path.clone()];
                if let FileChange::Renamed { from } = &change.kind {
                    paths.push(from.clone());
                }
                vec![
                    row_button("unstage", IconName::Minus, "Unstage Changes", cx).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.unstage(paths.clone(), window, cx);
                        }),
                    ),
                ]
            }
            Section::Unstaged => {
                let discard = path.clone();
                vec![
                    row_button("discard", IconName::Undo2, "Discard Changes", cx).on_click(
                        cx.listener(move |_, _, window, cx| {
                            Self::discard(vec![discard.clone()], window, cx);
                        }),
                    ),
                    row_button("stage", IconName::Plus, "Stage Changes", cx).on_click(cx.listener(
                        move |this, _, window, cx| this.stage(vec![path.clone()], window, cx),
                    )),
                ]
            }
            Section::Conflicts => vec![
                row_button("resolve", IconName::Plus, "Mark Resolved", cx).on_click(cx.listener(
                    move |this, _, window, cx| this.stage(vec![path.clone()], window, cx),
                )),
            ],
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
        let hover = theme.list_hover;
        let actions = Self::file_actions(section, change, cx);
        h_flex()
            .id(("scm-file", index))
            .w_full()
            .group(GROUP)
            .h(px(ROW_HEIGHT))
            .pl(px(18.0))
            .pr_2()
            .gap_1p5()
            .hover(move |style| style.bg(hover))
            .child(
                Icon::new(IconName::FileText)
                    .with_size(px(13.0))
                    .text_color(theme.muted_foreground),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .when(deleted, vireo_ui::gpui::Styled::line_through)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(theme.muted_foreground)
                    .child(dir),
            )
            .child(
                h_flex()
                    .invisible()
                    .group_hover(GROUP, vireo_ui::gpui::Styled::visible)
                    .children(actions),
            )
            .child(
                div()
                    .w(px(12.0))
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(color)
                    .child(letter),
            )
            .when(!deleted, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(open_event(section, open_path.clone()));
                    }))
            })
            .into_any_element()
    }
}

pub(crate) fn open(root: &Path) -> Result<Repository, GitError> {
    Repository::discover(root)?.ok_or_else(|| GitError::OutsideRepository(root.to_path_buf()))
}

fn letter_and_color(
    kind: &FileChange,
    theme: &vireo_ui::gpui::component::Theme,
) -> (&'static str, Hsla) {
    match kind {
        FileChange::Added => ("A", theme.success),
        FileChange::Untracked => ("U", theme.success),
        FileChange::Modified | FileChange::TypeChange => ("M", theme.warning),
        FileChange::Deleted => ("D", theme.danger),
        FileChange::Renamed { .. } => ("R", theme.info),
    }
}

fn row_button(id: &'static str, icon: IconName, tip: &'static str, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let hover = theme.list_active;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(20.0))
        .rounded(px(3.0))
        .cursor_pointer()
        .text_color(theme.muted_foreground)
        .hover(move |style| style.bg(hover))
        .child(Icon::new(icon).with_size(px(13.0)))
        .tooltip(vireo_ui::tooltip(tip))
}

impl ScmPanel {
    /// The commit button, with an arrow that opens the ways to commit and then push or sync.
    fn render_commit_button(
        &self,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let (background, foreground) = (theme.primary, theme.primary_foreground);
        let (busy, amend) = (self.busy, self.amend);
        let panel = cx.entity().downgrade();
        let lighten = foreground.opacity(0.14);
        let part = |id: &'static str| {
            div()
                .id(id)
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |style| style.bg(lighten))
        };
        h_flex()
            .h(px(28.0))
            .rounded(px(4.0))
            .bg(background)
            .text_color(foreground)
            .when(busy, |el| el.opacity(0.6))
            .child(
                part("scm-commit")
                    .flex_1()
                    .rounded_tl(px(4.0))
                    .rounded_bl(px(4.0))
                    .child(label)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.commit(AfterCommit::Nothing, window, cx);
                    })),
            )
            .child(div().w(px(1.0)).h(px(14.0)).bg(foreground.opacity(0.35)))
            .child(
                part("scm-commit-more")
                    .w(px(26.0))
                    .rounded_tr(px(4.0))
                    .rounded_br(px(4.0))
                    .child(Icon::new(IconName::ChevronDown).with_size(px(14.0)))
                    .tooltip(vireo_ui::tooltip("More Commit Actions"))
                    .dropdown_menu(move |_, _| {
                        let item = |label, icon, after| {
                            MenuItem::new(label).icon(icon).on_view(
                                &panel,
                                move |this, window, cx| {
                                    this.commit(after, window, cx);
                                },
                            )
                        };
                        // Amending rewrites a commit that may be published already, which a plain
                        // push refuses.
                        Menu::new()
                            .item(item("Commit", IconName::Check, AfterCommit::Nothing))
                            .item(
                                item("Commit & Push", IconName::ArrowUp, AfterCommit::Push)
                                    .disabled(amend),
                            )
                            .item(
                                item("Commit & Sync", IconName::RefreshCw, AfterCommit::Sync)
                                    .disabled(amend),
                            )
                    }),
            )
    }

    /// The branch, and the button that synchronizes it.
    fn render_branch_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let branch = self.branch.clone()?;
        let theme = cx.theme().clone();
        let (hover, muted) = (theme.list_hover, theme.muted_foreground);
        let sync = branch.can_sync.then(|| {
            let publish = branch.upstream.is_none();
            h_flex()
                .id("scm-sync")
                .h(px(22.0))
                .px_1p5()
                .gap_1()
                .rounded(px(3.0))
                .cursor_pointer()
                .text_size(px(12.0))
                .text_color(muted)
                .hover(move |style| style.bg(hover))
                .child(branch_summary::sync_icon(&branch, px(13.0), muted))
                .children(branch_summary::counts(&branch, muted))
                .tooltip(vireo_ui::tooltip(branch.tooltip()))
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
                .h(px(30.0))
                .flex_none()
                .px_2()
                .gap_1()
                .border_b_1()
                .border_color(theme.sidebar_border)
                .child(
                    h_flex()
                        .id("scm-branch")
                        .min_w_0()
                        .h(px(22.0))
                        .px_1p5()
                        .gap_1()
                        .rounded(px(3.0))
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .child(
                            Icon::new(IconName::GitBranch)
                                .with_size(px(13.0))
                                .text_color(muted),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(branch.name.clone()),
                        )
                        .tooltip(vireo_ui::tooltip("Checkout to…"))
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(CheckoutBranch), cx);
                        }),
                )
                .child(div().flex_1())
                .children(sync),
        )
    }

    /// The commit message, the commit button and the amend switch.
    fn render_commit_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            .child(
                div()
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.background)
                    .child(Textarea::new(&self.message).appearance(false).small()),
            )
            .child(self.render_commit_button(label, cx))
            .child(
                h_flex()
                    .id("scm-amend")
                    .cursor_pointer()
                    .gap_2()
                    .text_size(px(12.0))
                    .text_color(theme.muted_foreground)
                    .child(
                        div()
                            .size(px(13.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(if checked { theme.primary } else { theme.border })
                            .when(checked, |el| {
                                el.bg(theme.primary).child(
                                    Icon::new(IconName::Check)
                                        .with_size(px(10.0))
                                        .text_color(theme.primary_foreground),
                                )
                            }),
                    )
                    .child("Amend the last commit")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_amend(window, cx))),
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.root.is_none() {
            return v_flex()
                .p_3()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child("Open a folder in a git repository to see its changes.")
                .into_any_element();
        }
        let list = if self.rows.is_empty() {
            div()
                .px_3()
                .py_2()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(if self.read_error.is_some() {
                    ""
                } else {
                    "No changes."
                })
                .into_any_element()
        } else {
            uniform_list(
                "scm-rows",
                self.rows.len(),
                cx.processor(|this, range, _window, cx| this.render_rows(range, cx)),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(px(13.0))
            .children(self.render_branch_bar(cx))
            .child(self.render_commit_box(cx))
            .child(div().flex_1().min_h_0().flex().flex_col().child(list))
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
