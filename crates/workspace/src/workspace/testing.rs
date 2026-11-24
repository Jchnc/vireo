//! The Test Explorer in the window: listing the tests in the background,
//! running them as tasks, reading what the runs print, and showing how they
//! went in the editors.

use std::collections::VecDeque;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use vireo_editor_core::{Buffer, Point};
use vireo_editor_view::{Diagnostic, EditorView, Severity};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, Subscription, Window,
};

use super::Workspace;
use super::tasks::notify;
use crate::actions::{
    RefreshTests, RunAllTests, RunFailedTests, ShowTesting, StopTests, ToggleTestWatch,
};
use crate::scm_panel::state_card;
use crate::tasks::status::Outcome;
use crate::testing::model::{Event, TestCase};
use crate::testing::runner::{self, Batch, Detected, Error, Selection};
use crate::testing_panel::{Listing, Problem, RunRequest, TestEvent, TestPanel};

/// What tests reported is kept in the editors under this name, apart from
/// what tasks and language servers report.
const DIAGNOSTICS_ORIGIN: &str = "tests";

/// What the window knows of the Test Explorer.
pub(super) struct Testing {
    pub(super) panel: Entity<TestPanel>,
    _events: Subscription,
    /// Ends the listing that is going on, by being set.
    listing: Option<Arc<AtomicBool>>,
    /// The commands of the run that still wait their turn.
    queue: VecDeque<Batch>,
    /// The key of the task of the last run, which shows its output.
    last_key: Option<String>,
    /// Whether the tests were asked for once the view was shown.
    listed: bool,
}

impl Workspace {
    pub(super) fn new_testing(window: &mut Window, cx: &mut Context<Self>) -> Testing {
        let panel = cx.new(|cx| TestPanel::new(window, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.handle_test_event(event, window, cx);
        });
        Testing {
            panel,
            _events: events,
            listing: None,
            queue: VecDeque::new(),
            last_key: None,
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

    /// The folder the tests are in, when it is on this machine.
    fn test_root(&self) -> Option<PathBuf> {
        self.project
            .as_ref()
            .filter(|project| !vireo_remote::is_remote_path(&project.root))
            .map(|project| project.root.clone())
    }

    /// The folder was changed: the tests listed are not its own.
    pub(super) fn reset_testing(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.testing.listing.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.testing.queue.clear();
        self.testing.listed = false;
        let root = self.test_root();
        self.testing
            .panel
            .update(cx, |panel, cx| panel.set_root(root, cx));
        self.sync_run_states(cx);
    }

    /// The view in the sidebar. The tests are listed the first time it is
    /// drawn, so that a window that never shows it never builds them.
    pub(super) fn render_testing(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(_) = self.test_root() else {
            let theme = cx.theme().clone();
            return state_card(
                IconName::FlaskConical,
                theme.muted_foreground,
                "Tests run on this machine",
                "Open a folder on this computer to list its tests.",
                &theme,
            )
            .into_any_element();
        };
        if !self.testing.listed && self.testing.panel.read(cx).is_idle() {
            self.testing.listed = true;
            cx.spawn(async move |this, cx| {
                let _ = this.update(cx, Workspace::discover_tests);
            })
            .detach();
        }
        self.testing.panel.clone().into_any_element()
    }

    // --- Commands --------------------------------------------------------

    fn show_testing(&mut self, _: &ShowTesting, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
    }

    fn run_all_tests(&mut self, _: &RunAllTests, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
        self.run_tests(&RunRequest::All, window, cx);
    }

    fn run_failed_tests(
        &mut self,
        _: &RunFailedTests,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_testing_view(window, cx);
        self.run_tests(&RunRequest::Failed, window, cx);
    }

    fn stop_tests_action(&mut self, _: &StopTests, _: &mut Window, cx: &mut Context<Self>) {
        self.stop_tests(cx);
    }

    fn toggle_test_watch(&mut self, _: &ToggleTestWatch, _: &mut Window, cx: &mut Context<Self>) {
        self.testing.panel.update(cx, TestPanel::toggle_watching);
    }

    fn refresh_tests(&mut self, _: &RefreshTests, window: &mut Window, cx: &mut Context<Self>) {
        self.show_testing_view(window, cx);
        self.discover_tests(cx);
    }

    fn handle_test_event(
        &mut self,
        event: &TestEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            TestEvent::Discover => self.discover_tests(cx),
            TestEvent::Run(request) => self.run_tests(request, window, cx),
            TestEvent::Stop => self.stop_tests(cx),
            TestEvent::Open { path, line, column } => {
                let line = u32::try_from(*line).ok();
                let column = u32::try_from(*column).ok();
                self.open_file_at(path, line, column, window, cx);
            }
            TestEvent::ShowOutput => {
                if let Some(key) = self.testing.last_key.clone() {
                    self.show_task_terminal(&key, window, cx);
                } else {
                    notify(window, cx, "No tests have run yet.");
                }
            }
        }
    }

    // --- Listing ---------------------------------------------------------

    /// Lists the tests of the folder in the background, replacing the
    /// listing that is going on.
    pub(super) fn discover_tests(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.test_root() else {
            return;
        };
        if let Some(stop) = self.testing.listing.take() {
            stop.store(true, Ordering::Relaxed);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.testing.listing = Some(Arc::clone(&stop));
        self.testing.panel.update(cx, TestPanel::listing);
        cx.spawn(async move |this, cx| {
            let (at, flag) = (root.clone(), Arc::clone(&stop));
            let listing = cx
                .background_spawn(async move { list_tests(&at, &flag) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let current = this
                    .testing
                    .listing
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &stop));
                if current && this.test_root().as_ref() == Some(&root) {
                    this.testing.listing = None;
                    this.testing
                        .panel
                        .update(cx, |panel, cx| panel.discovered(listing, cx));
                    this.sync_run_states(cx);
                }
            });
        })
        .detach();
    }

    // --- Running ---------------------------------------------------------

    /// Runs the tests `request` names, one command for each tool.
    fn run_tests(&mut self, request: &RunRequest, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self.testing.panel.clone();
        if panel.read(cx).is_running() {
            notify(window, cx, "Tests are running already.");
            return;
        }
        let indices = panel.read(cx).cases_of(request);
        if indices.is_empty() {
            let word = match request {
                RunRequest::Failed => "No test failed the last time.",
                _ => "There are no tests to run.",
            };
            notify(window, cx, word);
            return;
        }
        self.run_cases(&indices, window, cx);
    }

    /// Runs the cases at `indices` of the panel's suite.
    fn run_cases(&mut self, indices: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        if self.task_root(window, cx).is_none() {
            return;
        }
        let batches = runner::batches(self.testing.panel.read(cx).suite(), indices);
        self.testing.queue = batches.into();
        self.testing
            .panel
            .update(cx, |panel, cx| panel.run_started(indices, cx));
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
        let (Some(root), Some(runner)) = (self.test_root(), runner::by_id(batch.runner)) else {
            self.end_test_run(cx);
            return;
        };
        let dir = if batch.project.is_empty() {
            root.clone()
        } else {
            root.join(&batch.project)
        };
        let mut task = {
            let panel = self.testing.panel.read(cx);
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
        self.testing
            .panel
            .update(cx, |panel, _| panel.focus_run(runner.id(), &batch.project));
        self.testing.last_key = Some(task.key());
        self.start_test_task(task, runner.id(), window, cx);
    }

    /// Ends the run that is going on, and those that wait behind it.
    fn stop_tests(&mut self, cx: &mut Context<Self>) {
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
        self.testing.panel.update(cx, TestPanel::run_ended);
        self.sync_run_states(cx);
    }

    /// A test task printed `events`.
    pub(super) fn test_output(&mut self, events: &[Event], cx: &mut Context<Self>) {
        if events.is_empty() {
            return;
        }
        let changed = self
            .testing
            .panel
            .update(cx, |panel, cx| panel.apply(events, cx));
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
        if !matches!(outcome, Outcome::Succeeded | Outcome::Stopped)
            && self.testing.queue.is_empty()
            && !self.testing.panel.read(cx).is_running()
        {
            self.explain_unreported(window, cx);
        }
    }

    /// A run ended badly: says so when it left tests without a result, which
    /// is how a build that failed looks.
    fn explain_unreported(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let counts = self.testing.panel.read(cx).suite().counts();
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
        if self.testing.panel.read(cx).is_running() {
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
        let panel = self.testing.panel.read(cx);
        if !panel.watching() || panel.is_running() {
            return;
        }
        let cases = panel.cases_in(path).to_vec();
        if !cases.is_empty() {
            self.run_cases(&cases, window, cx);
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
            .testing
            .panel
            .read(cx)
            .failures_in(&path)
            .into_iter()
            .map(|(line, failure)| (line, failure.message.clone()))
            .collect();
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
