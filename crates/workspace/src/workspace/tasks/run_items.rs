//! Run buttons: running the program or test an editor's gutter offers as a
//! task, and telling the editors how those runs went.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_editor_view::{EditorView, RunAction, RunState as ItemState, Runnable};
use vireo_ui::gpui::{AppContext as _, ClipboardItem, Context, Entity, Window};

use super::{Origin, RunState, notify, shell_of_tasks};
use crate::tasks::runnable::resolve::{Resolved, resolve};
use crate::tasks::runnable::results;
use crate::tasks::runnable::{Setup, task_for};
use crate::tasks::status::Outcome;
use crate::workspace::Workspace;

/// A run button asking for something, with what was found out to answer it.
struct Request {
    file: PathBuf,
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
        let view = editor.read(cx);
        let (Some(file), Some(language)) = (
            view.path().map(Path::to_path_buf),
            view.language().map(|language| language.name().to_owned()),
        ) else {
            notify(window, cx, "Save the file to run what is in it.");
            return;
        };
        let Some(root) = self.task_root(window, cx) else {
            return;
        };
        let known = self.tasks.cargo.clone();
        cx.spawn_in(window, async move |this, cx| {
            let (at, under) = (file.clone(), root.clone());
            let resolved = cx
                .background_spawn(async move { resolve(&language, &at, &under, known) })
                .await;
            let request = Request {
                file,
                runnable,
                action,
                resolved,
            };
            let _ = this.update_in(cx, |this, window, cx| {
                // Another folder was opened meanwhile.
                if this.project.as_ref().map(|project| &project.root) == Some(&root) {
                    this.run_resolved(request, window, cx);
                }
            });
        })
        .detach();
    }

    fn run_resolved(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let Request {
            file,
            runnable,
            action,
            resolved,
        } = request;
        if let Some(targets) = resolved.targets {
            self.tasks.cargo.get_or_insert(targets);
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
            Ok(task) => task,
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
                let Some(root) = self.project.as_ref().map(|project| project.root.clone()) else {
                    return;
                };
                match super::super::debug::launch_for(&runnable, &setup, &file, &root) {
                    Ok(launch) => self.begin_debug(&launch, window, cx),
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
        states.extend(self.testing.panel.read(cx).run_states(&path));
        editor.update(cx, |view, cx| view.set_run_states(states, cx));
        self.apply_test_diagnostics(editor, cx);
    }
}
