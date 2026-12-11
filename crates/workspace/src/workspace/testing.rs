//! The Test Explorer in the window: listing the tests in the background,
//! running them as tasks, reading what the runs print, and showing how they
//! went in the editors.
//!
//! Each folder of the window has its own tests, listed and shown in a section
//! of its own; one run goes on at a time, in one folder.

mod providers;

use std::collections::VecDeque;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vireo_editor_core::{Buffer, Point};
use vireo_editor_view::{Diagnostic, EditorView, Severity};
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, Subscription, Window,
};

use super::project::ProjectSource;
use super::tasks::notify;
use super::{Workspace, restricted};
use crate::actions::{
    RefreshTests, RunAllTests, RunFailedTests, ShowTesting, StopTests, ToggleTestWatch,
};

use crate::extensions::system;
use crate::tasks::Task;
use crate::tasks::status::Outcome;
use crate::testing::model::{Event, TestCase};
use crate::testing::provider;
use crate::testing::runner::{self, Batch, Detected, Error, Selection};
use crate::testing_panel::{self, Listing, Problem, RunRequest, TestEvent, TestPanel};
use crate::trust::Limit;

/// What tests reported is kept in the editors under this name, apart from
/// what tasks and language servers report.
const DIAGNOSTICS_ORIGIN: &str = "tests";

/// What the window knows of the runs of the Test Explorer.
#[derive(Default)]
pub(super) struct Testing {
    /// The commands of the run that still wait their turn.
    queue: VecDeque<Batch>,
    /// The key of the task of the last run, which shows its output.
    last_key: Option<String>,
    /// The folder whose tests the run that is going on, or the last one, is
    /// for.
    pub(super) running_in: Option<PathBuf>,
    /// A run button that waits for the tests to be listed.
    pub(super) waiting: Option<super::tasks::Waiting>,
    /// The run a provider of an extension is doing, if one is.
    provider_run: Option<ProviderRun>,
    /// The number the last run of a provider had.
    next_run: u64,
    /// What the last run of a provider printed, when the last run was one: the Output button
    /// shows it.
    provider_log: Option<providers::ProviderLog>,
}

/// A run asked of a provider, whose results are told by its number.
struct ProviderRun {
    provider: String,
    run: u64,
}

/// The tests of one folder, and the panel that shows them.
pub(super) struct TestSection {
    pub(super) panel: Entity<TestPanel>,
    _events: Subscription,
    /// Ends the listing that is going on, by being set.
    listing: Option<Arc<AtomicBool>>,
    /// Whether the tests were asked for once the view was shown.
    listed: bool,
}

impl Workspace {
    /// The section of the Test Explorer of the folder `root`.
    pub(super) fn new_test_section(
        root: &Path,
        source: &ProjectSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> TestSection {
        let panel = cx.new(|cx| TestPanel::new(window, cx));
        let local = matches!(source, ProjectSource::Local);
        panel.update(cx, |panel, cx| {
            panel.set_root(local.then(|| root.to_path_buf()), cx);
        });
        let root = root.to_path_buf();
        let events = cx.subscribe_in(&panel, window, move |this, _, event, window, cx| {
            this.focused_root = Some(root.clone());
            this.handle_test_event(&root, event, window, cx);
        });
        TestSection {
            panel,
            _events: events,
            listing: None,
            listed: false,
        }
    }

    /// Registers the testing commands on the workspace's root element.
    pub(super) fn testing_actions(
        root: vireo_ui::gpui::Div,
        cx: &mut Context<Self>,
    ) -> vireo_ui::gpui::Div {
        use vireo_ui::gpui::InteractiveElement as _;
        root.on_action(cx.listener(Self::show_testing))
            .on_action(cx.listener(Self::run_all_tests))
            .on_action(cx.listener(Self::run_failed_tests))
            .on_action(cx.listener(Self::stop_tests_action))
            .on_action(cx.listener(Self::toggle_test_watch))
            .on_action(cx.listener(Self::refresh_tests))
    }

    /// The folder the test commands are for, when it is on this machine.
    fn test_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        self.active_project(cx)
            .filter(|project| matches!(project.source, ProjectSource::Local))
            .map(|project| project.root.clone())
    }

    /// The panel of the tests of `root`.
    pub(super) fn test_panel_of(&self, root: &Path) -> Option<Entity<TestPanel>> {
        self.project_at(root)
            .map(|project| project.tests.panel.clone())
    }

    /// The panel of the tests that are running, or ran last.
    fn running_test_panel(&self) -> Option<Entity<TestPanel>> {
        self.test_panel_of(self.testing.running_in.as_deref()?)
    }

    /// The folders were changed: the tests listed are not necessarily
    /// theirs. The folders that were there before keep theirs.
    pub(super) fn reset_testing(&mut self, cx: &mut Context<Self>) {
        self.testing.queue.clear();
        for project in &mut self.projects {
            let local = matches!(project.source, ProjectSource::Local);
            let wanted = local.then(|| project.root.clone());
            if project.tests.panel.read(cx).root() == wanted.as_deref() {
                continue;
            }
            if let Some(stop) = project.tests.listing.take() {
                stop.store(true, Ordering::Relaxed);
            }
            project.tests.listed = false;
            project
                .tests
                .panel
                .update(cx, |panel, cx| panel.set_root(wanted, cx));
        }
        self.sync_run_states(cx);
    }

    /// The section of the Test Explorer for the folder at `index`. The tests
    /// are listed the first time it is drawn, so that a window that never
    /// shows it never builds them.
    pub(super) fn render_testing_of(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let project = &self.projects[index];
        if !matches!(project.source, ProjectSource::Local) {
            // A remote folder has no tests of Vireo's tools, but the providers of extensions
            // list theirs for it.
            if !system::test_providers(cx).is_empty() {
                let (root, panel) = (project.root.clone(), project.tests.panel.clone());
                if !project.tests.listed && panel.read(cx).is_idle() {
                    if let Some(project) = self.project_at_mut(&root) {
                        project.tests.listed = true;
                    }
                    cx.spawn(async move |this, cx| {
                        let _ = this.update(cx, Workspace::request_provider_listings);
                    })
                    .detach();
                }
                return panel.into_any_element();
            }
            let theme = cx.theme().clone();
            let files_only = self.files_only_host(&project.root);
            return testing_panel::elsewhere(
                self.has_several_folders(),
                files_only.as_deref(),
                &theme,
            );
        }
        let (root, panel) = (project.root.clone(), project.tests.panel.clone());
        if !project.tests.listed && panel.read(cx).is_idle() {
            if let Some(project) = self.project_at_mut(&root) {
                project.tests.listed = true;
            }
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, |this, cx| this.discover_tests(&root, cx));
            })
            .detach();
        }
        panel.into_any_element()
    }

    // --- Commands --------------------------------------------------------

    fn show_testing(&mut self, _: &ShowTesting, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
    }

    fn run_all_tests(&mut self, _: &RunAllTests, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
        if let Some(root) = self.test_root(cx) {
            self.run_tests(&root, &RunRequest::All, window, cx);
        }
    }

    fn run_failed_tests(
        &mut self,
        _: &RunFailedTests,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_testing_view(window, cx);
        if let Some(root) = self.test_root(cx) {
            self.run_tests(&root, &RunRequest::Failed, window, cx);
        }
    }

    fn stop_tests_action(&mut self, _: &StopTests, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_tests(cx);
    }

    fn toggle_test_watch(&mut self, _: &ToggleTestWatch, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(panel) = self
            .test_root(cx)
            .and_then(|root| self.test_panel_of(&root))
        {
            panel.update(cx, TestPanel::toggle_watching);
        }
    }

    fn refresh_tests(&mut self, _: &RefreshTests, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
        if let Some(root) = self.test_root(cx) {
            self.discover_tests(&root, cx);
        }
    }

    fn handle_test_event(
        &mut self,
        root: &Path,
        event: &TestEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestEvent::Discover => self.discover_tests(root, cx),
            TestEvent::Run(request) => self.run_tests(root, request, window, cx),
            TestEvent::Debug(request) => self.debug_tests(root, request, window, cx),
            TestEvent::Stop => self.stop_tests(cx),
            TestEvent::Open { path, line, column } => {
                let line = u32::try_from(*line).ok();
                let column = u32::try_from(*column).ok();
                self.open_file_at(path, line, column, window, cx);
            }
            TestEvent::Listed => self.run_waiting_item(root, window, cx),
            TestEvent::ShowOutput => {
                if self.testing.provider_log.is_some() {
                    self.show_provider_log(window, cx);
                } else if let Some(key) = self.testing.last_key.clone() {
                    self.show_task_terminal(&key, window, cx);
                } else {
                    notify(window, cx, "No tests have run yet.");
                }
            }
        }
    }

    // --- Listing ---------------------------------------------------------

    /// Lists the tests of the folder `root` in the background, replacing the
    /// listing that is going on.
    pub(super) fn discover_tests(&mut self, root: &Path, cx: &mut Context<Self>) {
        // The tools that list tests run the project's code, so a restricted folder lists none.
        let restricted = !crate::trust::standing(cx, root).is_trusted();
        let Some(project) = self.project_at_mut(root) else {
            return;
        };
        project
            .tests
            .panel
            .update(cx, |panel, cx| panel.set_restricted(restricted, cx));
        if restricted {
            if let Some(stop) = project.tests.listing.take() {
                stop.store(true, Ordering::Relaxed);
            }
            self.tests_unlisted(root);
            return;
        }
        if !matches!(project.source, ProjectSource::Local) {
            // The tests of providers do not depend on where the folder is.
            if self
                .projects
                .first()
                .is_some_and(|first| first.root == root)
            {
                self.request_provider_listings(cx);
            }
            return;
        }
        if let Some(stop) = project.tests.listing.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        project.tests.listing = Some(Arc::clone(&stop));
        let (root, panel) = (root.to_path_buf(), project.tests.panel.clone());
        panel.update(cx, TestPanel::listing);
        if self
            .projects
            .first()
            .is_some_and(|first| first.root == root)
        {
            self.request_provider_listings(cx);
        }
        cx.spawn(async move |this, cx| {
            let (at, flag) = (root.clone(), Arc::clone(&stop));
            let listing = cx
                .background_spawn(async move { list_tests(&at, &flag) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(project) = this.project_at_mut(&root) else {
                    return;
                };
                let current = project
                    .tests
                    .listing
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &stop));
                if current {
                    project.tests.listing = None;
                    project.tests.panel.update(cx, |panel, cx| {
                        let mut listing = listing;
                        // What providers listed is theirs to list again.
                        listing.cases.extend(panel.provider_cases());
                        panel.discovered(listing, cx);
                    });
                    this.sync_run_states(cx);
                }
            });
        })
        .detach();
    }

    // --- Running ---------------------------------------------------------

    /// Runs the tests of the folder `root` that `request` names, one command
    /// for each tool.
    pub(super) fn run_tests(
        &mut self,
        root: &Path,
        request: &RunRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if restricted::blocked(&mut self.restricted, root, Limit::Tests, window, cx) {
            return;
        }
        if self
            .running_test_panel()
            .is_some_and(|panel| panel.read(cx).is_running())
        {
            notify(window, cx, "Tests are running already.");
            return;
        }
        let Some(panel) = self.test_panel_of(root) else {
            return;
        };
        let indices = panel.read(cx).cases_of(request);
        if indices.is_empty() {
            let word = match request {
                RunRequest::Failed => "No test failed the last time.",
                _ => "There are no tests to run.",
            };
            notify(window, cx, word);
            return;
        }
        self.run_cases(root, &indices, window, cx);
    }

    /// Debugs the tests `request` names, which have to be of one tool and project.
    fn debug_tests(
        &mut self,
        root: &Path,
        request: &RunRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if restricted::blocked(&mut self.restricted, root, Limit::Debugging, window, cx) {
            return;
        }
        if self
            .running_test_panel()
            .is_some_and(|panel| panel.read(cx).is_running())
        {
            notify(window, cx, "Tests are running already.");
            return;
        }
        let Some(panel) = self.test_panel_of(root) else {
            return;
        };
        let (cases, indices, whole, everything) = {
            let read = panel.read(cx);
            let indices = read.cases_of(request);
            let batches = runner::batches(read.suite(), &indices);
            let [batch] = batches.as_slice() else {
                notify(window, cx, "Debug the tests of one tool at a time.");
                return;
            };
            if provider::debuggable(batch.runner) {
                let batch = Batch {
                    runner: batch.runner,
                    project: batch.project.clone(),
                    cases: batch.cases.clone(),
                    whole: batch.whole,
                    everything: batch.everything,
                };
                self.testing.running_in = Some(root.to_path_buf());
                panel.update(cx, |panel, cx| panel.run_started(&batch.cases, cx));
                self.start_provider_batch(&batch, true, window, cx);
                return;
            }
            let cases: Vec<TestCase> = batch
                .cases
                .iter()
                .map(|index| read.suite().cases()[*index].clone())
                .collect();
            (cases, batch.cases.clone(), batch.whole, batch.everything)
        };
        self.debug_listed_tests(root, (&cases, &indices), whole, everything, window, cx);
    }

    /// Runs the cases at `indices` of the suite of the folder `root`.
    fn run_cases(
        &mut self,
        root: &Path,
        indices: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.test_panel_of(root) else {
            return;
        };
        let batches = runner::batches(panel.read(cx).suite(), indices);
        self.testing.queue = batches.into();
        self.testing.running_in = Some(root.to_path_buf());
        panel.update(cx, |panel, cx| panel.run_started(indices, cx));
        self.sync_run_states(cx);
        self.start_next_batch(window, cx);
    }

    /// Starts the command at the head of the queue, or ends the run when
    /// none is left.
    fn start_next_batch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(batch) = self.testing.queue.pop_front() else {
            self.end_test_run(cx);
            return;
        };
        if provider::is_provider(batch.runner) {
            self.start_provider_batch(&batch, false, window, cx);
            return;
        }
        let (Some(root), Some(runner), Some(panel)) = (
            self.testing.running_in.clone(),
            runner::by_id(batch.runner),
            self.running_test_panel(),
        ) else {
            self.end_test_run(cx);
            return;
        };
        let dir = if batch.project.is_empty() {
            root.clone()
        } else {
            root.join(&batch.project)
        };
        let mut task = {
            let panel = panel.read(cx);
            let cases: Vec<&TestCase> = batch
                .cases
                .iter()
                .map(|index| &panel.suite().cases()[*index])
                .collect();
            runner.command(
                &dir,
                &Selection {
                    cases,
                    whole: batch.whole,
                    everything: batch.everything,
                },
            )
        };
        if !batch.project.is_empty() {
            task.cwd = Some(dir);
            task.name = format!("{} · {}", task.name, batch.project);
        }
        panel.update(cx, |panel, _| panel.focus_run(runner.id(), &batch.project));
        self.testing.last_key = Some(task.key());
        self.testing.provider_log = None;
        // The tests of a folder run there.
        let task = Task {
            cwd: task.cwd.or(Some(root)),
            ..task
        };
        self.start_test_task(task, runner.id(), window, cx);
    }

    /// Ends the run that is going on, and those that wait behind it.
    fn stop_tests(&mut self, cx: &mut Context<Self>) {
        if self.stop_provider_run(cx) {
            return;
        }
        self.testing.queue.clear();
        let task = self
            .testing
            .last_key
            .as_ref()
            .and_then(|key| self.running_task(key));
        if let Some(task) = task {
            self.stop_task(&task, cx);
        } else {
            self.end_test_run(cx);
        }
    }

    /// The run is over: what it left running did not report.
    fn end_test_run(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.running_test_panel() {
            panel.update(cx, TestPanel::run_ended);
        }
        self.sync_run_states(cx);
    }

    /// A test task printed `events`.
    pub(super) fn test_output(&mut self, events: &[Event], cx: &mut Context<Self>) {
        if events.is_empty() {
            return;
        }
        let Some(panel) = self.running_test_panel() else {
            return;
        };
        let changed = panel.update(cx, |panel, cx| panel.apply(events, cx));
        if changed {
            self.sync_run_states(cx);
        }
    }

    /// A test task ended: the next command runs, or the run is over.
    pub(super) fn test_run_exited(
        &mut self,
        events: &[Event],
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.test_output(events, cx);
        if outcome == Outcome::Stopped {
            self.testing.queue.clear();
        }
        self.start_next_batch(window, cx);
        let running = self
            .running_test_panel()
            .is_some_and(|panel| panel.read(cx).is_running());
        if !matches!(outcome, Outcome::Succeeded | Outcome::Stopped)
            && self.testing.queue.is_empty()
            && !running
        {
            self.explain_unreported(window, cx);
        }
    }

    /// A run ended badly: says so when it left tests without a result, which
    /// is how a build that failed looks.
    fn explain_unreported(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.running_test_panel() else {
            return;
        };
        let counts = panel.read(cx).suite().counts();
        if counts.done() == 0 {
            notify(
                window,
                cx,
                "The tests did not run. Show Output tells what went wrong.",
            );
        }
    }

    /// The terminal is gone, and the tests with it.
    pub(super) fn tests_lost_terminal(&mut self, cx: &mut Context<Self>) {
        self.testing.queue.clear();
        if self
            .running_test_panel()
            .is_some_and(|panel| panel.read(cx).is_running())
        {
            self.end_test_run(cx);
        }
    }

    /// A file was saved: with watching on, the tests it holds run again.
    pub(super) fn tests_file_saved(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root_for(path).map(Path::to_path_buf) else {
            return;
        };
        // Saving is not asking for a run: a restricted folder, whose tests are not run, is not
        // told so at every save.
        if restricted::restriction(&root, Limit::Tests, cx).is_some() {
            return;
        }
        let Some(panel) = self.test_panel_of(&root) else {
            return;
        };
        if self
            .running_test_panel()
            .is_some_and(|running| running.read(cx).is_running())
        {
            return;
        }
        let panel = panel.read(cx);
        if !panel.watching() {
            return;
        }
        let cases = panel.cases_in(path).to_vec();
        if !cases.is_empty() {
            self.run_cases(&root, &cases, window, cx);
        }
    }

    // --- In the editors --------------------------------------------------

    /// Marks, in `editor`, the tests of its file that failed: an error on
    /// the line each is declared on, which says why on hover.
    pub(super) fn apply_test_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let failures: Vec<(usize, String)> = self
            .root_for(&path)
            .and_then(|root| self.test_panel_of(root))
            .map(|panel| {
                panel
                    .read(cx)
                    .failures_in(&path)
                    .into_iter()
                    .map(|(line, failure)| (line, failure.message.clone()))
                    .collect()
            })
            .unwrap_or_default();
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let version = buffer.version();
            let diagnostics = failures
                .into_iter()
                .filter_map(|(line, message)| {
                    Some(Diagnostic {
                        range: line_span(&buffer, line)?,
                        severity: Severity::Error,
                        message,
                        source: Some("test".to_owned()),
                        code: None,
                        code_url: None,
                        details: vireo_editor_view::DiagnosticDetails::default(),
                    })
                })
                .collect();
            drop(buffer);
            view.set_diagnostics_from(DIAGNOSTICS_ORIGIN, version, diagnostics, cx);
        });
    }
}

/// The text of the 0-based `row`, without its indentation and its line end.
fn line_span(buffer: &Buffer, row: usize) -> Option<Range<usize>> {
    if row >= buffer.line_count() {
        return None;
    }
    let text = buffer.line(row).to_string();
    let text = text.trim_end_matches(['\n', '\r']);
    let start = text.len() - text.trim_start().len();
    let end = text.trim_end().len();
    (end > start).then(|| {
        buffer.point_to_offset(Point { row, column: start })
            ..buffer.point_to_offset(Point { row, column: end })
    })
}

/// How many tools list their tests at once.
const LISTING_THREADS: usize = 4;

/// Lists the tests under `root` with every tool that has some, in the
/// folder of each project, a few tools at a time.
fn list_tests(root: &Path, stop: &AtomicBool) -> Listing {
    let mut listing = Listing::default();
    let detected = runner::detected(root);
    for batch in detected.chunks(LISTING_THREADS) {
        let listed: Vec<Result<Vec<TestCase>, Error>> = std::thread::scope(|scope| {
            batch
                .iter()
                .map(|found| scope.spawn(move || list_project(root, found, stop)))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| {
                    handle.join().unwrap_or_else(|_| {
                        Err(Error::Failed("The tool stopped unexpectedly.".to_owned()))
                    })
                })
                .collect()
        });
        for (found, result) in batch.iter().zip(listed) {
            let label = found.runner.label();
            if !listing.tools.contains(&label) {
                listing.tools.push(label);
            }
            match result {
                Ok(cases) => listing.cases.extend(cases),
                Err(error) if stop.load(Ordering::Relaxed) => {
                    tracing::debug!(%error, "listing tests was stopped");
                    return listing;
                }
                Err(error) => listing
                    .problems
                    .push(Problem::new(label, &found.project, &error)),
            }
        }
    }
    runner::group_by_tool(&mut listing.cases);
    listing
}

/// The tests of one project of one tool, marked with the project.
fn list_project(root: &Path, found: &Detected, stop: &AtomicBool) -> Result<Vec<TestCase>, Error> {
    let dir = if found.project.is_empty() {
        root.to_path_buf()
    } else {
        root.join(&found.project)
    };
    let mut cases = found.runner.discover(&dir, stop)?;
    for case in &mut cases {
        case.project.clone_from(&found.project);
    }
    Ok(cases)
}
