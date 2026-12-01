//! The Testing view in the sidebar: the tests of the folder as a tree of
//! packages, files and modules, how their last runs went, and the buttons
//! that run them.
//!
//! The panel owns what is known about the tests ([`Suite`]) and draws it;
//! listing tests and running them is up to the workspace, which the panel
//! asks through [`TestEvent`] and which answers with [`TestPanel::discovered`],
//! [`TestPanel::apply`] and [`TestPanel::run_ended`].

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vireo_editor_view::RunState;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    UniformListScrollHandle, Window, div,
};

use vireo_ui::tool_strip::Tool;

use crate::tasks::runnable::resolve::slashed;
use crate::testing::model::{Counts, Event, Failure, Place, Status, Suite, TestCase};
use crate::testing::runner::Error;
use crate::testing::tree::{Keep, Tree};
use vireo_ui::zoom::zoomed;

mod detail;
mod rows;
mod states;
mod summary;

pub(crate) use states::elsewhere;

/// What the panel asks of the workspace.
pub(crate) enum TestEvent {
    /// List the tests again.
    Discover,
    /// Run some tests.
    Run(RunRequest),
    /// Run some tests with a debugger.
    Debug(RunRequest),
    /// End the run that is going on.
    Stop,
    /// Show a place in a file: lines and columns count from 1.
    Open {
        path: PathBuf,
        line: usize,
        column: usize,
    },
    /// Show the output of the last run.
    ShowOutput,
    /// The tools listed the tests, so that they can be asked for.
    Listed,
}

/// Which tests to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunRequest {
    All,
    /// Those that failed the last time.
    Failed,
    /// The cases at these positions of the suite.
    Cases(Range<usize>),
    /// The cases at these positions of the suite, which need not be next to
    /// each other: those of a class among the rest of the file's.
    Chosen(Vec<usize>),
}

/// What the panel has of the listing of tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Load {
    /// Nothing asked for yet.
    Idle,
    /// The tools are building and listing.
    Listing,
    Ready,
}

/// Why a tool could not list the tests of a project.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Problem {
    /// The tool's name, and the project's when it is not the folder itself.
    pub tool: String,
    pub reason: String,
    /// Whether the tool is not installed, which the reason says how to fix.
    pub missing: bool,
}

impl Problem {
    pub fn new(tool: &str, project: &str, error: &Error) -> Self {
        Self {
            tool: if project.is_empty() {
                tool.to_owned()
            } else {
                format!("{tool} in {project}")
            },
            reason: error.message().to_owned(),
            missing: matches!(error, Error::Missing(_)),
        }
    }
}

/// What a listing found.
#[derive(Default)]
pub(crate) struct Listing {
    pub cases: Vec<TestCase>,
    /// Why tools could not list their tests.
    pub problems: Vec<Problem>,
    /// The tools that have tests in the folder.
    pub tools: Vec<&'static str>,
}

/// How much room the panel has.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Room {
    /// The whole sidebar.
    Whole,
    /// One section among the sections of several folders, which has less:
    /// what is not tests takes a line then, not a card.
    Section,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a separate fact about the panel"
)]
pub(crate) struct TestPanel {
    root: Option<PathBuf>,
    suite: Suite,
    tree: Tree,
    /// How many tests of each node are in each status.
    counts: Vec<Counts>,
    /// The cases of each file, by [`file_key`].
    by_file: HashMap<String, Vec<usize>>,
    load: Load,
    /// The folder is restricted, so its tests are neither listed nor run.
    restricted: bool,
    problems: Vec<Problem>,
    tools: Vec<&'static str>,
    /// Keys of the groups folded away.
    folded: HashSet<String>,
    /// The key of the node the detail is about.
    selected: Option<String>,
    filter: Entity<InputState>,
    only_failed: bool,
    /// The nodes listed, as indices of the tree.
    rows: Vec<usize>,
    /// Whether the rows and counts must be worked out again.
    stale: bool,
    watching: bool,
    room: Room,
    /// When the run that is going on started.
    started: Option<Instant>,
    /// How long the last run took.
    took: Option<Duration>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _filter_changes: Subscription,
}

impl EventEmitter<TestEvent> for TestPanel {}

impl Focusable for TestPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

/// What names a file in [`TestPanel::by_file`] and compares equal however
/// the path was written.
pub(crate) fn file_key(path: &Path) -> String {
    let text = slashed(path);
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

impl TestPanel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tests"));
        let changes = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.stale = true;
                cx.notify();
            }
        });
        Self {
            root: None,
            suite: Suite::default(),
            tree: Tree::default(),
            counts: Vec::new(),
            by_file: HashMap::new(),
            load: Load::Idle,
            restricted: false,
            problems: Vec::new(),
            tools: Vec::new(),
            folded: HashSet::new(),
            selected: None,
            filter,
            only_failed: false,
            rows: Vec::new(),
            stale: true,
            watching: false,
            room: Room::Whole,
            started: None,
            took: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _filter_changes: changes,
        }
    }

    /// Shows the tests of the folder `root`, none yet.
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        self.root = root;
        self.install(Suite::default(), cx);
        self.load = Load::Idle;
        self.problems.clear();
        self.tools.clear();
        self.started = None;
        self.took = None;
        self.selected = None;
    }

    /// The folder whose tests the panel shows.
    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Sets whether the panel is one section among several.
    pub(crate) fn set_compact(&mut self, compact: bool, cx: &mut Context<Self>) {
        let room = if compact { Room::Section } else { Room::Whole };
        if self.room != room {
            self.room = room;
            cx.notify();
        }
    }

    /// Whether the panel is one section among several folders'.
    fn is_compact(&self) -> bool {
        self.room == Room::Section
    }

    /// Whether there are no tests to list, which the panel says in a line
    /// instead of the summary and the filter.
    pub(crate) fn is_vacant(&self) -> bool {
        self.suite.is_empty()
    }

    /// Whether the tests were never listed.
    pub(crate) fn is_idle(&self) -> bool {
        self.load == Load::Idle
    }

    /// Whether the tests were listed, and are not being listed again.
    pub(crate) fn is_ready(&self) -> bool {
        self.load == Load::Ready
    }

    pub(crate) fn watching(&self) -> bool {
        self.watching
    }

    pub(crate) fn is_running(&self) -> bool {
        self.started.is_some()
    }

    pub(crate) fn suite(&self) -> &Suite {
        &self.suite
    }

    /// The command of `runner` in `project` runs: its output is about the
    /// tests of that project.
    pub(crate) fn focus_run(&mut self, runner: &'static str, project: &str) {
        self.suite.focus(runner, project);
    }

    /// The tools are listing the tests.
    pub(crate) fn listing(&mut self, cx: &mut Context<Self>) {
        self.load = Load::Listing;
        cx.notify();
    }

    /// Tells whether the folder is restricted, which the panel says where its tests would be.
    pub(crate) fn set_restricted(&mut self, restricted: bool, cx: &mut Context<Self>) {
        if self.restricted != restricted {
            self.restricted = restricted;
            cx.notify();
        }
    }

    /// The tools listed their tests, keeping what the last runs showed.
    pub(crate) fn discovered(&mut self, listing: Listing, cx: &mut Context<Self>) {
        let mut tools = listing.tools;
        for case in &listing.cases {
            if let Some(label) = crate::testing::provider::label_of(case.runner)
                && !tools.contains(&label)
            {
                tools.push(label);
            }
        }
        let suite = Suite::new(listing.cases, &self.suite);
        self.problems = listing.problems;
        self.tools = tools;
        self.install(suite, cx);
        self.load = Load::Ready;
        cx.emit(TestEvent::Listed);
    }

    /// The cases the providers of extensions listed.
    pub(crate) fn provider_cases(&self) -> Vec<TestCase> {
        self.suite
            .cases()
            .iter()
            .filter(|case| crate::testing::provider::is_provider(case.runner))
            .cloned()
            .collect()
    }

    /// The provider `runner` listed `cases`, which take the place of what it listed before, and
    /// a tool that listed nothing before is among those that have tests.
    pub(crate) fn set_provider_cases(
        &mut self,
        runner: &'static str,
        cases: Vec<TestCase>,
        cx: &mut Context<Self>,
    ) {
        let mut all: Vec<TestCase> = self
            .suite
            .cases()
            .iter()
            .filter(|case| case.runner != runner)
            .cloned()
            .collect();
        all.extend(cases);
        if let Some(label) = crate::testing::provider::label_of(runner)
            && !self.tools.contains(&label)
        {
            self.tools.push(label);
        }
        self.problems.retain(|problem| problem.tool != runner);
        let suite = Suite::new(all, &self.suite);
        self.install(suite, cx);
        self.load = Load::Ready;
    }

    /// Takes away the tests of providers that are gone: whose id no tool and no extension has.
    pub(crate) fn drop_stale_providers(&mut self, cx: &mut Context<Self>) {
        let known = |runner: &str| {
            crate::testing::provider::is_provider(runner)
                || crate::testing::runner::by_id(runner).is_some()
        };
        if self.suite.cases().iter().all(|case| known(case.runner)) {
            return;
        }
        let kept: Vec<TestCase> = self
            .suite
            .cases()
            .iter()
            .filter(|case| known(case.runner))
            .cloned()
            .collect();
        let suite = Suite::new(kept, &self.suite);
        self.install(suite, cx);
    }

    /// A provider could not list its tests.
    pub(crate) fn provider_failed(&mut self, tool: &str, reason: String, cx: &mut Context<Self>) {
        self.problems.retain(|problem| problem.tool != tool);
        self.problems.push(Problem {
            tool: tool.to_owned(),
            reason,
            missing: false,
        });
        self.load = Load::Ready;
        cx.notify();
    }

    fn install(&mut self, suite: Suite, cx: &mut Context<Self>) {
        self.tree = Tree::build(suite.cases());
        self.by_file.clear();
        for (index, case) in suite.cases().iter().enumerate() {
            if let Some(location) = &case.location {
                self.by_file
                    .entry(file_key(&location.file))
                    .or_default()
                    .push(index);
            }
        }
        self.suite = suite;
        self.stale = true;
        cx.notify();
    }

    /// Takes in what a run's output said.
    pub(crate) fn apply(&mut self, events: &[Event], cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        // Tests the listing did not know, which the run reports.
        if let Some(suite) = self.suite.with_declared(events) {
            self.install(suite, cx);
            changed = true;
        }
        for event in events {
            changed |= self.suite.apply(event);
        }
        if changed {
            self.stale = true;
            cx.notify();
        }
        changed
    }

    /// A run starts for the cases at `indices`.
    pub(crate) fn run_started(&mut self, indices: &[usize], cx: &mut Context<Self>) {
        self.suite.mark(indices.iter().copied(), Status::Running);
        self.started = Some(Instant::now());
        self.stale = true;
        cx.notify();
    }

    /// The last run ended; the cases it left running did not report.
    pub(crate) fn run_ended(&mut self, cx: &mut Context<Self>) {
        self.suite.settle();
        self.took = self.started.take().map(|started| started.elapsed());
        self.stale = true;
        cx.notify();
    }

    /// The positions in the suite of the cases `request` names.
    pub(crate) fn cases_of(&self, request: &RunRequest) -> Vec<usize> {
        match request {
            RunRequest::All => (0..self.suite.len()).collect(),
            RunRequest::Failed => self.suite.failed(),
            RunRequest::Cases(range) => range.clone().collect(),
            RunRequest::Chosen(indices) => indices.clone(),
        }
    }

    /// The cases declared in the file at `path`.
    pub(crate) fn cases_in(&self, path: &Path) -> &[usize] {
        self.by_file.get(&file_key(path)).map_or(&[], Vec::as_slice)
    }

    /// The cases declared in the file at `path` that sit in the group whose
    /// names, outermost first, are `group`: the tests of a class.
    pub(crate) fn cases_in_group(&self, path: &Path, group: &[String]) -> Vec<usize> {
        let inside = format!("test:{}::", group.join("::"));
        self.cases_in(path)
            .iter()
            .copied()
            .filter(|index| {
                let key = self.suite.cases()[*index]
                    .location
                    .as_ref()
                    .and_then(|place| place.key.as_deref());
                key.is_some_and(|key| key.starts_with(&inside))
            })
            .collect()
    }

    /// How the last runs of the tests in the file at `path` went, as the
    /// editor's gutter keys them.
    pub(crate) fn run_states(&self, path: &Path) -> HashMap<String, RunState> {
        self.cases_in(path)
            .iter()
            .filter_map(|index| {
                let key = self.suite.cases()[*index].location.as_ref()?.key.clone()?;
                let state = match self.suite.status(*index) {
                    Status::Running => RunState::Running,
                    Status::Passed => RunState::Passed,
                    Status::Failed => RunState::Failed,
                    Status::NotRun | Status::Skipped => return None,
                };
                Some((key, state))
            })
            .collect()
    }

    /// The tests of the file at `path` that failed, with the line each is
    /// declared on (from 0) and why it failed.
    pub(crate) fn failures_in(&self, path: &Path) -> Vec<(usize, &Failure)> {
        self.cases_in(path)
            .iter()
            .filter_map(|index| {
                let line = self.suite.cases()[*index].location.as_ref()?.line;
                let failure = self.suite.outcome(*index).failure.as_ref()?;
                (self.suite.status(*index) == Status::Failed).then_some((line, failure))
            })
            .collect()
    }

    /// Whether to run the tests of a file again when it is saved.
    pub(crate) fn toggle_watching(&mut self, cx: &mut Context<Self>) {
        self.watching = !self.watching;
        cx.notify();
    }

    /// The path a place of a failure names, in the folder when relative.
    pub(crate) fn path_of(&self, place: &Place) -> PathBuf {
        let path = PathBuf::from(&place.path);
        match (&self.root, path.is_relative()) {
            (Some(root), true) => root.join(path),
            _ => path,
        }
    }

    fn filter_text(&self, cx: &App) -> String {
        self.filter.read(cx).value().trim().to_lowercase()
    }

    /// Works out the rows and the counts again after a change.
    fn refresh(&mut self, cx: &App) {
        if !self.stale {
            return;
        }
        self.stale = false;
        let query = self.filter_text(cx);
        let keep: Option<Keep> = (!query.is_empty() || self.only_failed).then(|| {
            self.tree.matching(&query, |index| {
                !self.only_failed || self.suite.status(index) == Status::Failed
            })
        });
        self.rows = self.tree.visible(&self.folded, keep.as_ref());
        self.counts = (0..self.tree.len())
            .map(|index| {
                let node = self.tree.node(index).map(|node| node.cases.clone());
                Counts::of(
                    node.into_iter()
                        .flatten()
                        .map(|case| self.suite.status(case)),
                )
            })
            .collect();
    }

    fn select(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.selected = key;
        cx.notify();
    }

    /// Folds a group away, or unfolds it.
    fn toggle_folded(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.folded.remove(key) {
            self.folded.insert(key.to_owned());
        }
        self.stale = true;
        cx.notify();
    }

    /// Folds every group away.
    pub(crate) fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.folded = self.tree.group_keys().map(str::to_owned).collect();
        self.stale = true;
        cx.notify();
    }

    fn toggle_only_failed(&mut self, cx: &mut Context<Self>) {
        self.only_failed = !self.only_failed;
        self.stale = true;
        cx.notify();
    }
}

/// The tools over the tree, for the sidebar's header: folding the groups
/// and listing the tests again.
pub(crate) fn tools(panel: &Entity<TestPanel>) -> Vec<Tool> {
    vec![
        Tool::new("tests-collapse", IconName::ChevronsDownUp, "Collapse All")
            .on_view(panel, |this, _, cx| this.collapse_all(cx)),
        Tool::new("tests-refresh", IconName::RefreshCw, "List the Tests Again")
            .on_view(panel, |_, _, cx| cx.emit(TestEvent::Discover)),
    ]
}

impl Render for TestPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(cx);
        let theme = cx.theme().clone();
        let body: AnyElement = match self.state(cx) {
            Some(state) => div().px_1().child(state).into_any_element(),
            None => self.render_tree(cx),
        };
        // A line has no use for the tally and the filter of tests that are not there.
        let bare = self.is_vacant();
        v_flex()
            .track_focus(&self.focus_handle)
            .size_full()
            .text_size(zoomed(13.0))
            .text_color(theme.sidebar_foreground)
            .when(!bare, |panel| panel.child(self.render_summary(cx)))
            .children(self.render_problems(cx))
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .children(self.render_detail(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_names_the_tool_and_the_project_it_is_in() {
        let missing = Error::Missing("vitest is not installed.".to_owned());

        let root = Problem::new("Vitest", "", &missing);
        let below = Problem::new("Vitest", "packages/app", &missing);

        assert_eq!(root.tool, "Vitest");
        assert_eq!(below.tool, "Vitest in packages/app");
        assert!(root.missing && below.missing);
        assert_eq!(root.reason, "vitest is not installed.");
        assert!(!Problem::new("Go", "", &Error::Failed("x".to_owned())).missing);
    }
}
