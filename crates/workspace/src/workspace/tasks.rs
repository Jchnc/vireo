//! Tasks in the window: choosing and running them in terminal sessions, and
//! showing the problems their output reports in the Problems panel and the
//! editors.

mod extension_runs;
mod run_items;
pub(super) use run_items::Waiting;
mod test_runs;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use vireo_editor_core::{Buffer, Edit};
use vireo_editor_view::{Diagnostic, DiagnosticDetails, EditorView, RelatedPlace, Severity};
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types::{Position, Range};
use vireo_terminal::{ShellKind, TerminalOptions, shell_kind};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Div, Entity, InteractiveElement as _, Window};
use vireo_ui::toast::Toast;

use super::{TerminalPanel, Workspace, restricted};
use crate::actions::{
    ConfigureTasks, RestartTask, RunBuildTask, RunTask, RunTestTask, ShowTaskOutput, TerminateTask,
};
use crate::bottom_tabs::Tab;
use crate::problems_panel::{Level, Problem, Related};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::tasks::cargo_task::{self, Sidecar};
use crate::tasks::config;
use crate::tasks::detect::{self, CrateTarget, Detected};
use crate::tasks::matcher::{self, CargoJson, Finding, MatcherKind, ProblemMatcher};
use crate::tasks::merge;
use crate::tasks::pick::{self, Choice};
use crate::tasks::place;
use crate::tasks::runnable::results;
use crate::tasks::status::Outcome;
use crate::tasks::store::{Reported, Store};
use crate::tasks::{Group, Task};
use crate::trust::Limit;

/// What the question before closing a folder says of the tasks `running` in it.
pub(super) fn running_tasks_message(running: &[String]) -> String {
    let (verb, pronoun) = if running.len() == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    format!(
        "{} {verb} still running in this folder. Closing the folder stops {pronoun}.",
        super::reopen::listing(running)
    )
}

/// What tasks reported is kept in the editors under this name, apart from
/// what language servers report.
const DIAGNOSTICS_ORIGIN: &str = "tasks";

/// What the window knows of tasks.
#[derive(Default)]
pub(super) struct TaskState {
    /// What the open folder describes, read in the background when first
    /// needed.
    found: Option<Known>,
    /// Whether a read is going on.
    reading: bool,
    /// The runs of this window, by the key of their task.
    runs: HashMap<String, Run>,
    /// The run the status bar shows: the last one started.
    last: Option<String>,
    /// What the runs reported.
    store: Store,
    /// The Cargo targets of each folder, once a run button needed them.
    cargo: HashMap<PathBuf, Arc<Vec<CrateTarget>>>,
}

/// The tasks of the folders, with what they were read with.
struct Known {
    /// The folders they were read in.
    roots: Vec<PathBuf>,
    /// Whether the manifests were scanned.
    auto: bool,
    detected: Detected,
}

struct Run {
    task: Task,
    cwd: PathBuf,
    matcher: ProblemMatcher,
    /// How the matcher reads, to make it again when the output starts over.
    matcher_kind: MatcherKind,
    /// The problems of the compiler, which cargo tells as JSON in a file of
    /// its own, when the task runs that way.
    messages: Option<Messages>,
    started: Instant,
    state: RunState,
    /// The item of a file's gutter the run was started for, if any.
    origin: Option<Origin>,
    /// How the tests of a Rust run went, by their full names.
    tests: HashMap<String, bool>,
    /// The Test Explorer's reading of the output, when it started the run.
    test: Option<test_runs::TestRun>,
    /// The extension and the terminal it started, when the run is that terminal: what the
    /// terminal prints and how it ends go to the script.
    listener: Option<(String, u64)>,
    /// Scripts waiting to hear how the run ends.
    waiters: Vec<vireo_extensions::Token>,
}

/// The JSON messages of a cargo run, which are read as the run keeps them.
struct Messages {
    file: Sidecar,
    parser: CargoJson,
}

impl Messages {
    /// The problems the messages kept since the last call tell.
    fn read(&mut self) -> Vec<Finding> {
        self.file
            .lines()
            .iter()
            .filter_map(|line| self.parser.read(line))
            .collect()
    }
}

/// The program or test a run button started a task for.
#[derive(Clone)]
struct Origin {
    file: PathBuf,
    /// The key of the item, as its editor knows it.
    item: String,
    /// The modules of the file, which libtest names tests with.
    module: Vec<String>,
}

enum RunState {
    /// `stopping` once the user asked it to end.
    Running {
        stopping: bool,
    },
    Done {
        outcome: Outcome,
        took: Duration,
    },
}

/// The run shown in the status bar.
pub(crate) struct TaskStatus {
    pub name: String,
    pub phase: Phase,
}

pub(crate) enum Phase {
    Running,
    Done(Outcome, Duration),
}

pub(super) fn notify(window: &mut Window, cx: &mut Context<Workspace>, message: &str) {
    window.push_notification(Toast::info(message.to_owned()), cx);
}

/// The kind of shell tasks run in, for the command lines the lists show.
fn shell_of_tasks(cx: &Context<Workspace>) -> ShellKind {
    let shell = crate::settings::terminal_settings(cx).shell;
    let options = TerminalOptions {
        shell: (!shell.trim().is_empty()).then(|| PathBuf::from(shell.trim())),
        ..TerminalOptions::default()
    };
    shell_kind(&options)
}

/// Why a task cannot run on `host`, which only transfers files.
fn files_only_reason(host: &str) -> String {
    format!("{host} only transfers files, so tasks cannot run there.")
}

/// What a list shows of a task after its label: its command line, with the
/// folder it belongs to before it when the window has several.
fn shown_command(task: &Task, kind: ShellKind) -> String {
    match &task.scope {
        Some(scope) => format!("{} \u{b7} {}", scope.name, task.command_line(kind)),
        None => task.command_line(kind),
    }
}

fn level_of(severity: matcher::Severity) -> Level {
    match severity {
        matcher::Severity::Error => Level::Error,
        matcher::Severity::Warning => Level::Warning,
        matcher::Severity::Info => Level::Info,
    }
}

/// `printed`, a path as a tool wrote it, as it is shown: from `root` when it is inside it.
pub(super) fn shown_path(printed: &str, root: Option<&Path>) -> String {
    root.and_then(|root| Path::new(printed).strip_prefix(root).ok())
        .map_or_else(
            || printed.to_owned(),
            |relative| relative.to_string_lossy().into_owned(),
        )
}

/// A problem as the Problems panel lists it, its other places shown from `root`.
fn problem_of(finding: &Finding, source: &str, root: Option<&Path>) -> Problem {
    let place = |column: u32| Position::new(finding.line - 1, column - 1);
    Problem {
        level: level_of(finding.severity),
        message: finding.message.clone(),
        source: Some(source.to_owned()),
        code: finding.code.clone(),
        code_url: finding.code_url.clone(),
        range: Range::new(
            place(finding.column),
            place(finding.end_column.unwrap_or(finding.column)),
        ),
        encoding: PositionEncoding::Utf16,
        related: finding
            .related
            .iter()
            .map(|related| Related {
                message: related.message.clone(),
                path: PathBuf::from(&related.path),
                position: Position::new(
                    related.line.saturating_sub(1),
                    related.column.saturating_sub(1),
                ),
                place: format!(
                    "{}:{}:{}",
                    shown_path(&related.path, root),
                    related.line,
                    related.column
                ),
            })
            .collect(),
    }
}

/// What the editor adds to a problem's message on hover: the other places
/// it points at, the notes and the fixes that fit the text of `buffer`,
/// which is the file at `path`. Places are shown relative to `root`.
fn details_of(
    buffer: &Buffer,
    path: &Path,
    root: Option<&Path>,
    finding: &Finding,
) -> DiagnosticDetails {
    let shown = |printed: &str| shown_path(printed, root);
    DiagnosticDetails {
        related: finding
            .related
            .iter()
            .map(|related| RelatedPlace {
                message: related.message.clone(),
                place: format!(
                    "{}:{}:{}",
                    shown(&related.path),
                    related.line,
                    related.column
                ),
                target: format!("{}#L{},{}", related.path, related.line, related.column),
            })
            .collect(),
        notes: finding.notes.clone(),
        fixes: finding
            .fixes
            .iter()
            .filter_map(|fix| fix_of(buffer, path, fix))
            .collect(),
    }
}

/// The fix as edits of `buffer`, the text of the file at `path`; `None`
/// when it changes another file or the text is not what the tool saw.
fn fix_of(buffer: &Buffer, path: &Path, fix: &matcher::Fix) -> Option<vireo_editor_view::Fix> {
    let edits = fix
        .edits
        .iter()
        .map(|edit| {
            if Path::new(&edit.path) != path {
                return None;
            }
            let start = place::offset(buffer, edit.line, edit.column)?;
            let end = place::offset(buffer, edit.end_line, edit.end_column)?.max(start);
            let unchanged = edit
                .original
                .as_deref()
                .is_none_or(|original| buffer.slice(start..end) == original);
            unchanged.then(|| Edit {
                range: start..end,
                text: edit.text.clone(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(vireo_editor_view::Fix {
        title: fix.title.clone(),
        edits,
    })
}

impl Workspace {
    /// Registers the task commands on the workspace's root element.
    pub(super) fn task_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::run_task))
            .on_action(cx.listener(Self::run_build_task))
            .on_action(cx.listener(Self::run_test_task))
            .on_action(cx.listener(Self::terminate_task))
            .on_action(cx.listener(Self::restart_task))
            .on_action(cx.listener(Self::configure_tasks))
            .on_action(cx.listener(Self::show_task_output))
    }

    // --- Commands --------------------------------------------------------

    /// Lists every task of the folder; the one chosen runs.
    fn run_task(&mut self, _: &RunTask, window: &mut Window, cx: &mut Context<Self>) {
        self.read_tasks(window, cx, |this, window, cx| {
            let tasks = this.found_tasks();
            this.pick_task(&tasks, "Select the task to run", window, cx);
        });
    }

    /// Runs the default build task, or asks which when there is not just one.
    fn run_build_task(&mut self, _: &RunBuildTask, window: &mut Window, cx: &mut Context<Self>) {
        self.run_group(Group::Build, "Select the build task to run", window, cx);
    }

    /// Runs the default test task, or asks which when there is not just one.
    fn run_test_task(&mut self, _: &RunTestTask, window: &mut Window, cx: &mut Context<Self>) {
        self.run_group(Group::Test, "Select the test task to run", window, cx);
    }

    fn run_group(
        &mut self,
        group: Group,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.read_tasks(window, cx, move |this, window, cx| {
            let mut tasks = this.found_tasks();
            // With several folders the keys are for the one being worked in, when it has a task
            // of the group.
            if let (true, Some(root)) = (this.has_several_folders(), this.active_root(cx)) {
                tasks = pick::narrowed_to(&tasks, &root, group);
            }
            match pick::for_group(&tasks, group) {
                Choice::Run(task) => this.start_task(task, window, cx),
                Choice::Pick(tasks) => this.pick_task(&tasks, placeholder, window, cx),
            }
        });
    }

    /// Ends the task that is running, or the one chosen from those that are.
    fn terminate_task(&mut self, _: &TerminateTask, window: &mut Window, cx: &mut Context<Self>) {
        self.with_running_task(
            "Select the task to terminate",
            window,
            cx,
            |this, task, _, cx| {
                this.stop_task(&task, cx);
            },
        );
    }

    /// Runs the task that is running again, or the one chosen from those
    /// that are.
    fn restart_task(&mut self, _: &RestartTask, window: &mut Window, cx: &mut Context<Self>) {
        self.with_running_task("Select the task to restart", window, cx, Self::start_task);
    }

    /// Opens `.vireo/tasks.json`, creating it with a starting point first
    /// when the folder has none.
    fn configure_tasks(&mut self, _: &ConfigureTasks, window: &mut Window, cx: &mut Context<Self>) {
        if self.task_roots().is_empty() {
            // Says why there are no tasks.
            self.task_root(window, cx);
            return;
        }
        self.pick_root(
            "Select the folder whose tasks to configure",
            window,
            cx,
            |this, root, window, cx| {
                let path = root.join(config::DIR).join(config::FILE);
                let fs = this.remote_fs(&path);
                cx.spawn_in(window, async move |this, cx| {
                    let target = path.clone();
                    let created = cx
                        .background_spawn(async move {
                            match fs {
                                Some(fs) => config::create_starter_on(&*fs, &target).await,
                                None => config::create_starter(&target),
                            }
                        })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| match created {
                        Ok(()) => this.open_path(path, window, cx),
                        Err(err) => window.push_notification(
                            Toast::error(err.to_string()).title("The tasks file could not be made"),
                            cx,
                        ),
                    });
                })
                .detach();
            },
        );
    }

    /// Shows the terminal of the task the status bar names.
    fn show_task_output(
        &mut self,
        _: &ShowTaskOutput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.tasks.last.clone() {
            self.show_task_terminal(&key, window, cx);
        }
    }

    /// Shows the terminal of the task `key`.
    pub(super) fn show_task_terminal(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((terminal, _)) = &self.terminal else {
            return;
        };
        if terminal.update(cx, |panel, cx| panel.show_task(key, window, cx)) {
            self.bottom = Some(Tab::Terminal);
            cx.notify();
        }
    }

    // --- Finding tasks ---------------------------------------------------

    /// The folder tasks run in when they say nothing else: the one the
    /// active file is in, or a word to the user about why there is none.
    pub(super) fn task_root(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<PathBuf> {
        let Some(project) = self.active_project(cx) else {
            notify(window, cx, "Open a folder to run its tasks.");
            return None;
        };
        Some(project.root.clone())
    }

    /// The folders that have tasks, each with the name it is called by.
    fn task_roots(&self) -> Vec<(String, PathBuf)> {
        self.folder_names()
            .into_iter()
            .zip(&self.projects)
            .map(|(name, project)| (name, project.root.clone()))
            .collect()
    }

    /// What the tasks of `roots` are read from: the folders, and the hosts of those on one.
    fn task_folders(&self, roots: Vec<(String, PathBuf)>, cx: &App) -> Vec<detect::TaskFolder> {
        roots
            .into_iter()
            .map(|(name, root)| detect::TaskFolder {
                host: self.remote_mapping(&root),
                trusted: crate::trust::standing(cx, &root).is_trusted(),
                name,
                root,
            })
            .collect()
    }

    pub(super) fn found_tasks(&self) -> Vec<Task> {
        self.tasks
            .found
            .as_ref()
            .map(|found| found.detected.tasks.clone())
            .unwrap_or_default()
    }

    /// Runs `then` once the folder's tasks are known: now when they are,
    /// otherwise after reading the manifests off the interface thread.
    pub(super) fn read_tasks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let roots = self.task_roots();
        if roots.is_empty() {
            // Says why there are none.
            self.task_root(window, cx);
            return;
        }
        let paths: Vec<PathBuf> = roots.iter().map(|(_, root)| root.clone()).collect();
        let auto = self.window_settings.tasks.auto_detect;
        let current = self
            .tasks
            .found
            .as_ref()
            .is_some_and(|found| found.roots == paths && found.auto == auto);
        if current {
            then(self, window, cx);
            return;
        }
        if self.tasks.reading {
            return;
        }
        self.tasks.reading = true;
        let folders = self.task_folders(roots.clone(), cx);
        cx.spawn_in(window, async move |this, cx| {
            let detected = cx
                .background_spawn(async move { detect::detect_all(&folders, auto).await })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.tasks.reading = false;
                // Other folders were opened meanwhile.
                if this.task_roots() != roots {
                    return;
                }
                if !detected.problems.is_empty() {
                    window.push_notification(
                        Toast::warning(detected.problems.join("\n"))
                            .title("Some tasks were left out"),
                        cx,
                    );
                }
                let mut detected = detected;
                this.tasks_found_bare(&paths, cx);
                detected
                    .tasks
                    .extend(crate::extensions::tasks_for(roots.first(), cx));
                this.tasks.found = Some(Known {
                    roots: paths,
                    auto,
                    detected,
                });
                then(this, window, cx);
            });
        })
        .detach();
    }

    /// A manifest or the tasks file was saved: the tasks are read again
    /// the next time they are asked for.
    pub(super) fn task_files_saved(&mut self, path: &Path) {
        if detect::is_manifest(path) {
            self.tasks.found = None;
            self.tasks.cargo.clear();
        }
    }

    /// The tasks are read again the next time they are asked for, as when the extensions that
    /// declare some change.
    pub(super) fn forget_found_tasks(&mut self) {
        self.tasks.found = None;
    }

    /// The folder was changed: what was found and reported is no longer
    /// about it.
    pub(super) fn reset_tasks(&mut self, cx: &mut Context<Self>) {
        self.tasks.found = None;
        self.tasks.cargo.clear();
        self.tasks.store = Store::default();
        self.sync_task_problems(cx);
    }

    // --- Choosing --------------------------------------------------------

    /// Keys of the tasks run in the open folder, the latest first, as
    /// remembered from earlier runs of the window too.
    fn recent_tasks(&mut self) -> Vec<String> {
        let Some(root) = self.project_root().map(Path::to_path_buf) else {
            return Vec::new();
        };
        self.remembered_tasks(&root)
    }

    /// Notes that the task `key` was run in the open folder.
    fn remember_task(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(root) = self.project_root().map(Path::to_path_buf) else {
            return;
        };
        self.record_task_run(&root, key, cx);
    }

    /// Asks which of `tasks` to run, those run lately first.
    fn pick_task(
        &mut self,
        tasks: &[Task],
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let recent = self.recent_tasks();
        let ordered = pick::ordered(tasks, &recent);
        // A task that would run on a host that only transfers files is listed, but not offered.
        let offers = pick::offered(ordered, |task| self.task_blocked(task, cx));
        let kind = shell_of_tasks(cx);
        let items = offers
            .iter()
            .map(|offer| QuickItem {
                label: offer.task.label().into(),
                detail: shown_command(&offer.task, kind).into(),
                disabled: offer.blocked.is_some(),
                tooltip: offer.blocked.clone().map(Into::into),
                ..QuickItem::default()
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: placeholder.into(),
            items,
            empty_text: Some(
                "No tasks found. \"Tasks: Configure Tasks\" starts .vireo/tasks.json.".into(),
            ),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some(offer) = item.and_then(|index| offers.get(index)) {
                this.focus_active(window, cx);
                this.start_task(offer.task.clone(), window, cx);
            }
        });
    }

    /// Why `task` cannot run, when the folder it runs in is restricted or is on a host that only
    /// transfers files.
    fn task_blocked(&self, task: &Task, cx: &Context<Self>) -> Option<String> {
        let cwd = task
            .cwd
            .clone()
            .or_else(|| task.scope.as_ref().map(|scope| scope.root.clone()))
            .or_else(|| self.active_project(cx).map(|project| project.root.clone()))?;
        if let Some(reason) = restricted::restriction(&cwd, Limit::Tasks, cx) {
            return Some(reason.to_owned());
        }
        self.files_only_host(&cwd)
            .map(|host| files_only_reason(&host))
    }

    /// Runs `then` with the task that is running, asking which when several
    /// are.
    fn with_running_task(
        &mut self,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Task, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let mut running: Vec<&Run> = self
            .tasks
            .runs
            .values()
            .filter(|run| matches!(run.state, RunState::Running { .. }))
            .collect();
        running.sort_by_key(|run| std::cmp::Reverse(run.started));
        let running: Vec<Task> = running.into_iter().map(|run| run.task.clone()).collect();
        match running.as_slice() {
            [] => notify(window, cx, "No task is running."),
            [only] => then(self, only.clone(), window, cx),
            _ => {
                let kind = shell_of_tasks(cx);
                let items = running
                    .iter()
                    .map(|task| QuickItem {
                        label: task.label().into(),
                        detail: shown_command(task, kind).into(),
                        ..QuickItem::default()
                    })
                    .collect();
                let options = QuickInputOptions {
                    placeholder: placeholder.into(),
                    items,
                    ..QuickInputOptions::default()
                };
                self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
                    if let Some(task) = item.and_then(|index| running.get(index)) {
                        this.focus_active(window, cx);
                        then(this, task.clone(), window, cx);
                    }
                });
            }
        }
    }

    // --- Running ---------------------------------------------------------

    /// Starts `task` in its terminal session, replacing a run of it that is
    /// still going, and shows the session without taking the focus.
    pub(super) fn start_task(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        self.start_task_for(task, None, window, cx);
    }

    /// Starts `task` as for `start_task`, for the item `origin` of a file
    /// when it comes from a run button.
    fn start_task_for(
        &mut self,
        task: Task,
        origin: Option<Origin>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_task(task, origin, None, window, cx);
    }

    /// Starts `task`, which runs tests with the tool called `runner`, whose
    /// output the Test Explorer reads.
    pub(super) fn start_test_task(
        &mut self,
        task: Task,
        runner: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_task(task, None, Some(runner), window, cx);
    }

    /// Starts `task` as for `start_task_for`; `runner` is the id of the test
    /// tool whose output the Test Explorer reads, when it started the task.
    fn begin_task(
        &mut self,
        task: Task,
        origin: Option<Origin>,
        runner: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A task runs where it says, else in the folder it was found in, else in the folder
        // being worked in.
        let named = task
            .cwd
            .clone()
            .or_else(|| task.scope.as_ref().map(|scope| scope.root.clone()));
        let cwd = if let Some(cwd) = named {
            cwd
        } else {
            let Some(root) = self.task_root(window, cx) else {
                return;
            };
            root
        };
        if restricted::blocked(&mut self.restricted, &cwd, Limit::Tasks, window, cx) {
            return;
        }
        if let Some(host) = self.files_only_host(&cwd) {
            // Said instead of starting a terminal that could only fail.
            window.push_notification(
                Toast::warning(format!(
                    "{host} only transfers files, so nothing can run there. Change the \
                     connection to the SSH kind to run tasks on the host."
                ))
                .title(format!("{} cannot run", task.label())),
                cx,
            );
            return;
        }
        let key = task.key();
        self.ensure_terminal(window, cx);
        self.tasks.store.clear(&key);
        self.remember_task(&key, cx);
        self.tasks.last = Some(key.clone());
        // A cargo task reports its problems as JSON, in a file of its own,
        // while its terminal shows what cargo would have printed. On a host
        // the terminal's own session does what the helper does here, and the
        // paths cargo prints are the host's.
        let host_cwd = self
            .remote_mapping(&cwd)
            .and_then(|host| host.to_remote(&cwd));
        let messages = match &host_cwd {
            Some(host_cwd) => cargo_task::host_json_task(&task).map(|launched| {
                let parser = CargoJson::new(Path::new(host_cwd));
                (
                    launched,
                    Messages {
                        file: Sidecar::new(),
                        parser,
                    },
                )
            }),
            None => std::env::current_exe().ok().and_then(|exe| {
                let file = Sidecar::new();
                cargo_task::json_task(&task, &exe, file.path()).map(|launched| {
                    let parser = CargoJson::new(&cwd);
                    (launched, Messages { file, parser })
                })
            }),
        };
        let (launched, messages) = match messages {
            Some((launched, messages)) => (launched, Some(messages)),
            None => (task.clone(), None),
        };
        // The file a session on a host keeps the messages in.
        let json = host_cwd
            .as_ref()
            .and(messages.as_ref())
            .map(|messages| messages.file.path().to_path_buf());
        self.tasks.runs.insert(
            key,
            Run {
                task,
                cwd: cwd.clone(),
                matcher: ProblemMatcher::new(launched.matcher),
                matcher_kind: launched.matcher,
                messages,
                started: Instant::now(),
                state: RunState::Running { stopping: false },
                origin,
                tests: HashMap::new(),
                test: runner.and_then(|runner| test_runs::TestRun::new(runner, &cwd)),
                listener: None,
                waiters: Vec::new(),
            },
        );
        let clear = self.window_settings.tasks.clear_terminal;
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, cx| {
                panel.run_task(launched, &cwd, clear, json, cx);
            });
        }
        self.bottom = Some(Tab::Terminal);
        self.sync_task_problems(cx);
        self.sync_run_states(cx);
        cx.notify();
    }

    /// What the running tasks are called, the one started first first.
    pub(super) fn running_task_labels(&self) -> Vec<String> {
        let mut running: Vec<&Run> = self
            .tasks
            .runs
            .values()
            .filter(|run| matches!(run.state, RunState::Running { .. }))
            .collect();
        running.sort_by_key(|run| run.started);
        running.into_iter().map(|run| run.task.label()).collect()
    }

    /// What the tasks running in the folder `root` are called, the one started first first.
    pub(super) fn running_task_labels_in(&self, root: &Path) -> Vec<String> {
        let mut running: Vec<&Run> = self
            .tasks
            .runs
            .values()
            .filter(|run| {
                matches!(run.state, RunState::Running { .. }) && run.cwd.starts_with(root)
            })
            .collect();
        running.sort_by_key(|run| run.started);
        running.into_iter().map(|run| run.task.label()).collect()
    }

    /// Asks the tasks running in the folder `root` to end, as it leaves the window.
    pub(super) fn stop_tasks_in(&mut self, root: &Path, cx: &mut Context<Self>) {
        let running: Vec<Task> = self
            .tasks
            .runs
            .values()
            .filter(|run| {
                matches!(run.state, RunState::Running { .. }) && run.cwd.starts_with(root)
            })
            .map(|run| run.task.clone())
            .collect();
        for task in running {
            self.stop_task(&task, cx);
        }
    }

    /// Closes the terminal sessions of the tasks run in the folder that is closing, and forgets
    /// how those runs went: they were about the folder. Tasks still running end with them.
    pub(super) fn close_task_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let running: Vec<String> = self
            .tasks
            .runs
            .iter()
            .filter(|(_, run)| matches!(run.state, RunState::Running { .. }))
            .map(|(key, _)| key.clone())
            .collect();
        // What waits for a run, such as the Test Explorer, is told that it ended.
        for key in running {
            self.task_closed(&key, window, cx);
        }
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, TerminalPanel::close_task_sessions);
        }
        self.tasks.runs.clear();
        self.tasks.last = None;
        self.sync_run_states(cx);
        cx.notify();
    }

    /// The task of the run `key`, while it runs.
    pub(super) fn running_task(&self, key: &str) -> Option<Task> {
        let run = self.tasks.runs.get(key)?;
        matches!(run.state, RunState::Running { .. }).then(|| run.task.clone())
    }

    /// Asks the process of `task` to end.
    pub(super) fn stop_task(&mut self, task: &Task, cx: &mut Context<Self>) {
        let key = task.key();
        if let Some(run) = self.tasks.runs.get_mut(&key)
            && let RunState::Running { stopping } = &mut run.state
        {
            *stopping = true;
        }
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, _| panel.terminate_task(&key));
        }
    }

    /// The task `key` was asked to run again from its terminal.
    pub(super) fn rerun_task(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((task, origin, runner)) = self.tasks.runs.get(key).map(|run| {
            (
                run.task.clone(),
                run.origin.clone(),
                run.test.as_ref().map(test_runs::TestRun::runner),
            )
        }) {
            self.begin_task(task, origin, runner, window, cx);
        }
    }

    /// The task `key` printed `lines`: the problems in them are reported.
    pub(super) fn task_output(
        &mut self,
        key: &str,
        lines: &[String],
        restarted: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.tasks.runs.get_mut(key) else {
            return;
        };
        if restarted {
            // The lines come again from the top.
            run.matcher = ProblemMatcher::new(run.matcher_kind);
            run.tests.clear();
            self.tasks.store.clear(key);
            if let Some(test) = &mut run.test {
                test.restart();
            }
        }
        if let Some((extension, id)) = run.listener.as_ref().filter(|_| !restarted) {
            crate::extensions::system::terminal_event(
                extension,
                *id,
                vireo_extensions::TerminalEvent::Output(lines.to_vec()),
                cx,
            );
        }
        let events = run.test.as_mut().map(|test| test.feed(lines));
        let mut tested = false;
        if run.origin.is_some() {
            for (name, passed) in lines.iter().filter_map(|line| results::libtest(line)) {
                tested |= run.tests.insert(name, passed) != Some(passed);
            }
        }
        let mut found: Vec<Finding> = lines
            .iter()
            .flat_map(|line| run.matcher.feed(line))
            .collect();
        found.extend(run.messages.iter_mut().flat_map(Messages::read));
        // A run that starts over forgot what it reported before.
        if self.tasks.store.add(key, &run.cwd, found) || restarted {
            self.sync_task_problems(cx);
        }
        if tested {
            self.sync_run_states(cx);
        }
        if let Some(events) = events {
            self.test_output(&events, cx);
        }
    }

    /// The task `key` ended: what its output still held back is reported and
    /// the status bar tells how it went.
    pub(super) fn task_exited(
        &mut self,
        key: &str,
        code: Option<i32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(run) = self.tasks.runs.get_mut(key) else {
            return;
        };
        let stopping = matches!(run.state, RunState::Running { stopping: true });
        let mut rest = run.matcher.finish();
        rest.extend(run.messages.iter_mut().flat_map(Messages::read));
        let outcome = Outcome::of_exit(code, stopping);
        let took = run.started.elapsed();
        run.state = RunState::Done { outcome, took };
        let events = run.test.as_mut().map(test_runs::TestRun::finish);
        if let Some((extension, id)) = run.listener.take() {
            crate::extensions::system::terminal_event(
                &extension,
                id,
                vireo_extensions::TerminalEvent::Exited(code),
                cx,
            );
            self.extensions.terminals.remove(&(extension, id));
        }
        for token in std::mem::take(&mut run.waiters) {
            crate::extensions::answer(&token, Ok(extension_runs::outcome_value(outcome)), cx);
        }
        self.tasks.store.add(key, &run.cwd, rest);
        self.sync_task_problems(cx);
        self.sync_run_states(cx);
        if let Some(events) = events {
            self.test_run_exited(&events, outcome, window, cx);
        }
        self.debug_task_exited(key, outcome, window, cx);
        cx.notify();
    }

    /// The tab of the task `key` was closed, which ended it.
    pub(super) fn task_closed(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(run) = self.tasks.runs.get_mut(key)
            && let RunState::Running { stopping } = &mut run.state
        {
            *stopping = true;
        }
        self.task_exited(key, None, window, cx);
    }

    /// The terminal is gone, and the tasks in it with it.
    pub(super) fn tasks_lost_terminal(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = self
            .tasks
            .runs
            .iter()
            .filter(|(_, run)| matches!(run.state, RunState::Running { .. }))
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            if let Some(run) = self.tasks.runs.get_mut(&key) {
                run.state = RunState::Done {
                    outcome: Outcome::Stopped,
                    took: run.started.elapsed(),
                };
            }
        }
        self.tests_lost_terminal(cx);
        self.sync_run_states(cx);
        cx.notify();
    }

    /// The run the status bar shows.
    pub(super) fn task_status(&self) -> Option<TaskStatus> {
        let run = self.tasks.runs.get(self.tasks.last.as_ref()?)?;
        Some(TaskStatus {
            name: run.task.label(),
            phase: match run.state {
                RunState::Running { .. } => Phase::Running,
                RunState::Done { outcome, took } => Phase::Done(outcome, took),
            },
        })
    }

    // --- Problems --------------------------------------------------------

    /// The label a problem is listed under: the tool that found it, or the
    /// task when the matcher cannot tell.
    fn source_of(&self, key: &str, finding: &Finding) -> String {
        if finding.source.is_empty() {
            self.tasks
                .runs
                .get(key)
                .map_or_else(|| key.to_owned(), |run| run.task.name.clone())
        } else {
            finding.source.to_owned()
        }
    }

    /// Every problem tasks reported, by file, whoever else reports it too.
    pub(super) fn reported_problems(&self) -> BTreeMap<PathBuf, Vec<Problem>> {
        let mut files: BTreeMap<PathBuf, Vec<Problem>> = BTreeMap::new();
        for (key, reported) in self.tasks.store.all() {
            let source = self.source_of(key, &reported.finding);
            files
                .entry(reported.path.clone())
                .or_default()
                .push(problem_of(
                    &reported.finding,
                    &source,
                    self.root_for(&reported.path),
                ));
        }
        files
    }

    /// Shows what tasks reported in the Problems panel and in the editors.
    fn sync_task_problems(&mut self, cx: &mut Context<Self>) {
        self.schedule_problems_refresh(cx);
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.apply_task_diagnostics(editor, cx);
        }
    }

    /// Underlines in `editor` what tasks reported for its file.
    pub(super) fn apply_task_diagnostics(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let served = self.served_problems(&path);
        let root = self.root_for(&path);
        // What a language server shows as well is left to it, and what
        // another task reported just the same is shown once.
        let mut reported: Vec<(&Reported, String)> = self
            .tasks
            .store
            .in_file(&path)
            .map(|(key, reported)| (reported, self.source_of(key, &reported.finding)))
            .collect();
        let problems: Vec<Problem> = reported
            .iter()
            .map(|(reported, source)| problem_of(&reported.finding, source, root))
            .collect();
        let mut fresh = merge::fresh(served, &problems).into_iter();
        reported.retain(|_| fresh.next().unwrap_or(false));
        editor.update(cx, |view, cx| {
            let buffer = view.editor().buffer();
            let version = buffer.version();
            let diagnostics = reported
                .into_iter()
                .filter_map(|(reported, source)| {
                    let finding = &reported.finding;
                    Some(Diagnostic {
                        range: place::underline(
                            &buffer,
                            finding.line,
                            finding.column,
                            finding.end_column,
                        )?,
                        severity: match finding.severity {
                            matcher::Severity::Error => Severity::Error,
                            matcher::Severity::Warning => Severity::Warning,
                            matcher::Severity::Info => Severity::Information,
                        },
                        message: finding.message.clone(),
                        source: Some(source),
                        code: finding.code.clone(),
                        code_url: finding.code_url.clone(),
                        details: details_of(&buffer, &path, root, finding),
                    })
                })
                .collect();
            drop(buffer);
            view.set_diagnostics_from(DIAGNOSTICS_ORIGIN, version, diagnostics, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_before_closing_a_folder_names_what_stops() {
        let names =
            |count: usize| -> Vec<String> { (1..=count).map(|n| format!("task {n}")).collect() };
        assert_eq!(
            running_tasks_message(&names(1)),
            "task 1 is still running in this folder. Closing the folder stops it."
        );
        assert_eq!(
            running_tasks_message(&names(2)),
            "task 1, task 2 are still running in this folder. Closing the folder stops them."
        );
        assert!(
            running_tasks_message(&names(5)).starts_with("task 1, task 2, task 3 and 2 more are")
        );
    }

    #[test]
    fn a_files_only_host_is_named_in_the_reason() {
        let reason = files_only_reason("nas");
        assert!(reason.starts_with("nas only transfers files"), "{reason}");
    }

    fn finding(severity: matcher::Severity, end_column: Option<u32>) -> Finding {
        Finding {
            path: "src/main.rs".to_owned(),
            line: 9,
            column: 18,
            end_column,
            severity,
            message: "mismatched types\nexpected `u32`".to_owned(),
            code: Some("E0308".to_owned()),
            source: "cargo",
            code_url: None,
            related: Vec::new(),
            notes: Vec::new(),
            fixes: Vec::new(),
        }
    }

    #[test]
    fn a_problem_has_the_places_zero_based_and_the_label_it_was_given() {
        let problem = problem_of(
            &finding(matcher::Severity::Warning, Some(24)),
            "cargo",
            None,
        );

        assert_eq!(problem.level, Level::Warning);
        assert_eq!(problem.source.as_deref(), Some("cargo"));
        assert_eq!(problem.message, "mismatched types\nexpected `u32`");
        assert_eq!(problem.range.start, Position::new(8, 17));
        assert_eq!(problem.range.end, Position::new(8, 23));
        assert_eq!(problem.encoding, PositionEncoding::Utf16);
    }

    #[test]
    fn without_an_end_the_problem_marks_its_start() {
        let problem = problem_of(&finding(matcher::Severity::Error, None), "make", None);

        assert_eq!(problem.level, Level::Error);
        assert_eq!(problem.range.start, problem.range.end);
        assert_eq!(
            level_of(matcher::Severity::Info),
            Level::Info,
            "notes are information"
        );
    }

    #[test]
    fn a_problem_lists_its_other_places_from_the_folder_with_where_they_open() {
        let mut found = finding(matcher::Severity::Error, None);
        found.related = vec![matcher::Related {
            path: "/work/app/src/lib.rs".to_owned(),
            line: 7,
            column: 3,
            message: "value moved here".to_owned(),
        }];
        let problem = problem_of(&found, "rustc", Some(Path::new("/work/app")));
        let [place] = problem.related.as_slice() else {
            panic!("one related place");
        };
        assert_eq!(place.message, "value moved here");
        assert_eq!(
            place.place,
            format!("{}:7:3", Path::new("src/lib.rs").display())
        );
        assert_eq!(place.path, PathBuf::from("/work/app/src/lib.rs"));
        // The place a click opens is zero-based.
        assert_eq!(place.position, Position::new(6, 2));
        let outside = problem_of(&found, "rustc", None);
        assert_eq!(outside.related[0].place, "/work/app/src/lib.rs:7:3");
    }

    #[test]
    fn a_problem_carries_the_page_of_its_code() {
        let mut found = finding(matcher::Severity::Error, None);
        found.code_url = Some("https://doc.rust-lang.org/error_codes/E0308.html".to_owned());

        let problem = problem_of(&found, "rustc", None);

        assert_eq!(
            problem.code_url.as_deref(),
            Some("https://doc.rust-lang.org/error_codes/E0308.html")
        );
    }

    fn fix(path: &str, original: Option<&str>, text: &str) -> matcher::Fix {
        matcher::Fix {
            title: "Use is_empty".to_owned(),
            certain: true,
            edits: vec![matcher::FixEdit {
                path: path.to_owned(),
                line: 2,
                column: 8,
                end_line: 2,
                end_column: 24,
                original: original.map(str::to_owned),
                text: text.to_owned(),
            }],
        }
    }

    const SOURCE: &str = "fn f(items: &[u8]) {\n    if items.len() == 0 {}\n}\n";

    #[test]
    fn a_fix_is_edits_of_the_buffer_when_it_has_the_text_the_tool_saw() {
        let buffer = Buffer::new(SOURCE);
        let file = Path::new("/p/src/main.rs");

        let fix = fix_of(
            &buffer,
            file,
            &fix(
                "/p/src/main.rs",
                Some("items.len() == 0"),
                "items.is_empty()",
            ),
        )
        .expect("a fix");

        assert_eq!(fix.title, "Use is_empty");
        assert_eq!(fix.edits.len(), 1);
        assert_eq!(
            buffer.slice(fix.edits[0].range.clone()).to_string(),
            "items.len() == 0"
        );
        assert_eq!(fix.edits[0].text, "items.is_empty()");
    }

    #[test]
    fn a_fix_is_left_out_when_the_text_changed_or_it_is_for_another_file() {
        let buffer = Buffer::new(SOURCE);
        let file = Path::new("/p/src/main.rs");

        let moved_on = fix(
            "/p/src/main.rs",
            Some("items.len() > 0"),
            "items.is_empty()",
        );
        let elsewhere = fix("/p/src/lib.rs", None, "items.is_empty()");
        let past_the_end = matcher::Fix {
            edits: vec![matcher::FixEdit {
                line: 40,
                end_line: 40,
                ..fix("/p/src/main.rs", None, "x").edits[0].clone()
            }],
            ..fix("/p/src/main.rs", None, "x")
        };

        assert_eq!(fix_of(&buffer, file, &moved_on), None);
        assert_eq!(fix_of(&buffer, file, &elsewhere), None);
        assert_eq!(fix_of(&buffer, file, &past_the_end), None);
        // Without what the tool saw, there is nothing to compare.
        assert!(fix_of(&buffer, file, &fix("/p/src/main.rs", None, "x")).is_some());
    }

    #[test]
    fn other_places_are_shown_from_the_folder_and_link_to_the_file() {
        let buffer = Buffer::new(SOURCE);
        let mut found = finding(matcher::Severity::Error, None);
        found.related.push(matcher::Related {
            path: "/p/src/lib.rs".to_owned(),
            line: 10,
            column: 16,
            message: "value moved here".to_owned(),
        });
        found.notes.push("help: consider borrowing".to_owned());

        let details = details_of(
            &buffer,
            Path::new("/p/src/main.rs"),
            Some(Path::new("/p")),
            &found,
        );

        assert_eq!(details.related.len(), 1);
        assert_eq!(details.related[0].message, "value moved here");
        assert_eq!(
            details.related[0].place.replace('\\', "/"),
            "src/lib.rs:10:16"
        );
        assert_eq!(details.related[0].target, "/p/src/lib.rs#L10,16");
        assert_eq!(details.notes, ["help: consider borrowing"]);
        assert_eq!(details.fixes, Vec::new());
    }
}
