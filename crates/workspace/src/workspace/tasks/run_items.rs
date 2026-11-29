//! Run buttons: running the program or test an editor's gutter offers as a
//! task, and telling the editors how those runs went.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::{EditorView, RunAction, RunState as ItemState, Runnable, RunnableKind};
use vireo_language::scan;
use vireo_ui::gpui::{AppContext as _, ClipboardItem, Context, Entity, Window};

use super::super::debug::{Jvm, JvmTarget, Launch};
use super::{Origin, RunState, notify, shell_of_tasks};
use crate::tasks::runnable::resolve::{Resolved, resolve};
use crate::tasks::runnable::results;
use crate::tasks::runnable::{Setup, task_for};
use crate::tasks::status::Outcome;
use crate::testing::model::TestCase;
use crate::testing::runner::{self, Selection};
use crate::testing_panel::RunRequest;
use crate::workspace::Workspace;

/// A run button of a file whose tests the Test Explorer lists, which waits
/// for the listing.
pub(in crate::workspace) struct Waiting {
    root: PathBuf,
    file: PathBuf,
    runnable: Runnable,
    action: RunAction,
}

/// A run button asking for something, with what was found out to answer it.
struct Request {
    file: PathBuf,
    /// The folder it runs in.
    root: PathBuf,
    runnable: Runnable,
    action: RunAction,
    resolved: Resolved,
}

impl Workspace {
    /// A run button of `editor` was used, or its menu's Run or Copy Command
    /// chosen: what the project needs for it is read in the background, then
    /// the task runs or its command is copied.
    pub(in crate::workspace) fn run_requested(
        &mut self,
        editor: &Entity<EditorView>,
        runnable: Runnable,
        action: RunAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if runnable.kind == RunnableKind::Request {
            self.http_run_requested(editor, &runnable, action, window, cx);
            return;
        }
        let view = editor.read(cx);
        let (Some(file), Some(language)) = (
            view.path().map(Path::to_path_buf),
            view.run_language().map(str::to_owned),
        ) else {
            notify(window, cx, "Save the file to run what is in it.");
            return;
        };
        // The tests of the languages whose tools run them, as Java's are, are
        // listed by the Test Explorer, which knows how each tool does; the
        // programs are run from the file.
        let listed = scan::language_of(&file).is_some() && runnable.kind != RunnableKind::Main;
        // The file runs in the folder that holds it, else in the one worked in.
        let root = if let Some(root) = self.root_for(&file) {
            root.to_path_buf()
        } else {
            let Some(root) = self.task_root(window, cx) else {
                return;
            };
            root
        };
        if listed {
            let waiting = Waiting {
                root,
                file,
                runnable,
                action,
            };
            self.run_listed_item(waiting, &language, window, cx);
            return;
        }
        let known = self.tasks.cargo.get(&root).cloned();
        cx.spawn_in(window, async move |this, cx| {
            let (at, under) = (file.clone(), root.clone());
            let resolved = cx
                .background_spawn(async move { resolve(&language, &at, &under, known) })
                .await;
            let request = Request {
                file,
                root: root.clone(),
                runnable,
                action,
                resolved,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // The folder was taken out meanwhile.
                if this.project_at(&root).is_some() {
                    this.run_resolved(request, window, cx);
                }
            });
        })
        .detach();
    }

    /// A run button of a test the Test Explorer lists was used: the test is
    /// run as the explorer runs it, once the tests are listed.
    fn run_listed_item(
        &mut self,
        waiting: Waiting,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.test_panel_of(&waiting.root) else {
            notify(window, cx, "The tests of this folder cannot be run here.");
            return;
        };
        if !panel.read(cx).is_ready() {
            // The listing tells when it is done.
            let listing = !panel.read(cx).is_idle();
            let root = waiting.root.clone();
            self.testing.waiting = Some(waiting);
            if !listing {
                self.discover_tests(&root, cx);
            }
            notify(window, cx, "Listing the tests first.");
            return;
        }
        let (indices, cases) = {
            let panel = panel.read(cx);
            let suite = panel.suite();
            let indices = if waiting.runnable.kind == RunnableKind::Group {
                panel.cases_in_group(&waiting.file, &waiting.runnable.path)
            } else {
                suite
                    .declared_as(
                        panel.cases_in(&waiting.file),
                        &waiting.runnable.key(),
                        waiting.runnable.line,
                    )
                    .into_iter()
                    .collect()
            };
            let cases: Vec<TestCase> = indices
                .iter()
                .map(|index| suite.cases()[*index].clone())
                .collect();
            (indices, cases)
        };
        if cases.is_empty() {
            notify(
                window,
                cx,
                "The Test Explorer does not list this test. Its tool may not be installed: the Test Explorer says.",
            );
            return;
        }
        if waiting.action == RunAction::CopyCommand {
            let whole = waiting.runnable.kind == RunnableKind::Group;
            Self::copy_listed_command(&waiting.root, &cases, whole, window, cx);
        } else if waiting.action == RunAction::Debug {
            let whole = waiting.runnable.kind == RunnableKind::Group;
            self.debug_listed_tests(&waiting.root, &cases, whole, false, language, window, cx);
        } else {
            self.run_tests(&waiting.root, &RunRequest::Chosen(indices), window, cx);
        }
    }

    /// Debugs `cases`, which are all of one tool and project: the tests of the tools that a
    /// debugger can follow, which are run by the tool as the Test Explorer runs them, with the
    /// debugger joining the program that runs them.
    #[expect(
        clippy::too_many_arguments,
        reason = "what the selection and the window say"
    )]
    pub(in crate::workspace) fn debug_listed_tests(
        &mut self,
        root: &Path,
        cases: &[TestCase],
        whole: bool,
        everything: bool,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(case) = cases.first() else {
            return;
        };
        let Some(runner) = runner::by_id(case.runner).filter(|runner| runner.id() == "java") else {
            notify(
                window,
                cx,
                &format!("Debugging {language} tests is not available yet. Run the test instead."),
            );
            return;
        };
        let dir = if case.project.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&case.project)
        };
        let task = runner.command(
            &dir,
            &Selection {
                cases: cases.iter().collect(),
                whole,
                everything,
            },
        );
        let name = match cases {
            [only] => only.name.clone(),
            many => format!("{} tests", many.len()),
        };
        let launch = Launch::Jvm(Box::new(Jvm {
            name: format!("Debug {name}"),
            target: JvmTarget::Tests { task, dir },
        }));
        self.begin_debug(&launch, root, window, cx);
    }

    /// Puts on the clipboard the command that runs `cases`, which are all of
    /// one tool and project, as the Test Explorer runs them: `whole` when they
    /// are the tests of a class or the like, which are selected together.
    fn copy_listed_command(
        root: &Path,
        cases: &[TestCase],
        whole: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(case) = cases.first() else {
            return;
        };
        let Some(runner) = runner::by_id(case.runner) else {
            return;
        };
        let dir = if case.project.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&case.project)
        };
        let task = runner.command(
            &dir,
            &Selection {
                cases: cases.iter().collect(),
                whole,
                everything: false,
            },
        );
        let line = task.command_line(shell_of_tasks(cx));
        cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
        notify(window, cx, &format!("Copied: {line}"));
    }

    /// The tests of `root` were listed: the run button that waited for it runs.
    pub(in crate::workspace) fn run_waiting_item(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .testing
            .waiting
            .as_ref()
            .is_none_or(|waiting| waiting.root != root)
        {
            return;
        }
        if let Some(waiting) = self.testing.waiting.take() {
            let language = scan::language_of(&waiting.file).unwrap_or("these");
            self.run_listed_item(waiting, language, window, cx);
        }
    }

    fn run_resolved(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let Request {
            file,
            root,
            runnable,
            action,
            resolved,
        } = request;
        if let Some(targets) = resolved.targets {
            self.tasks.cargo.entry(root.clone()).or_insert(targets);
        }
        let setup = match resolved.setup {
            Ok(setup) => setup,
            Err(message) => {
                notify(window, cx, &message);
                return;
            }
        };
        let name = file
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let task = match task_for(&runnable, &setup, &name) {
            Ok(mut task) => {
                task.cwd.get_or_insert(root.clone());
                task
            }
            Err(message) => {
                notify(window, cx, &message);
                return;
            }
        };
        match action {
            RunAction::Run => {
                let module = match &setup {
                    Setup::Rust { module, .. } => module.clone(),
                    _ => Vec::new(),
                };
                let origin = Origin {
                    file,
                    item: runnable.key(),
                    module,
                };
                self.start_task_for(task, Some(origin), window, cx);
            }
            RunAction::Debug => {
                match super::super::debug::launch_for(&runnable, &setup, &file, &root) {
                    Ok(launch) => self.begin_debug(&launch, &root, window, cx),
                    Err(message) => notify(window, cx, &message),
                }
            }
            RunAction::CopyCommand => {
                let line = task.command_line(shell_of_tasks(cx));
                cx.write_to_clipboard(ClipboardItem::new_string(line.clone()));
                notify(window, cx, &format!("Copied: {line}"));
            }
        }
    }

    /// How the last runs of the items of the file at `path` went, as the
    /// editor keys its items: the tests a Rust run named, then what each
    /// run says of its own item.
    fn run_states(&self, path: &Path) -> HashMap<String, ItemState> {
        let runs = || {
            self.tasks
                .runs
                .values()
                .filter_map(|run| run.origin.as_ref().map(|origin| (run, origin)))
                .filter(|(_, origin)| origin.file == path)
        };
        let mut states: HashMap<String, ItemState> = HashMap::new();
        for (run, origin) in runs() {
            states.extend(results::states(&run.tests, &origin.module));
        }
        for (run, origin) in runs() {
            let state = match &run.state {
                RunState::Running { .. } => ItemState::Running,
                RunState::Done { outcome, .. } => match outcome {
                    Outcome::Succeeded => ItemState::Passed,
                    Outcome::Failed(_) => ItemState::Failed,
                    Outcome::Stopped => continue,
                },
            };
            states.insert(origin.item.clone(), state);
        }
        states.extend(self.http_states(path));
        states
    }

    /// Tells every open editor how the runs of its file went.
    pub(in crate::workspace) fn sync_run_states(&self, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.apply_run_states(editor, cx);
        }
    }

    /// Tells `editor` how the runs of its file went.
    pub(in crate::workspace) fn apply_run_states(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let mut states = self.run_states(&path);
        // What the Test Explorer knows is as recent as the runs it started.
        if let Some(panel) = self
            .root_for(&path)
            .and_then(|root| self.test_panel_of(root))
        {
            states.extend(panel.read(cx).run_states(&path));
        }
        editor.update(cx, |view, cx| view.set_run_states(states, cx));
        self.apply_test_diagnostics(editor, cx);
    }
}
