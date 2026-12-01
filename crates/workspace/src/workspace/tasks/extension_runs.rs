//! Terminals and tasks that extensions start. A terminal is a task whose command may be left
//! out, run in a session of the terminal panel as tasks are, and whose lines and end go to the
//! script that opened it.

use serde_json::{Value, json};
use vireo_extensions::{TerminalEvent, TerminalSpec, Token};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Window};
use vireo_ui::toast::Toast;

use super::super::extension_requests::extension_name;
use crate::extensions::{self, system};
use crate::tasks::status::Outcome;
use crate::tasks::{MatcherKind, Scope, Source, Task};
use crate::workspace::Workspace;

impl Workspace {
    /// Starts the terminal `id` of `extension`.
    pub(in crate::workspace) fn open_extension_terminal(
        &mut self,
        extension: &str,
        id: u64,
        spec: TerminalSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self
            .active_project(cx)
            .or_else(|| self.projects.first())
            .map(|project| project.root.clone());
        let Some(root) = root else {
            window.push_notification(
                Toast::warning("Open a folder before a terminal can start.")
                    .title(extension_name(extension, cx)),
                cx,
            );
            system::terminal_event(extension, id, TerminalEvent::Exited(None), cx);
            return;
        };
        let cwd = match spec.cwd.as_deref() {
            Some(cwd) => root.join(cwd),
            None => root,
        };
        let task = Task {
            source: Source::Extension,
            name: spec.name,
            command: spec.command.unwrap_or_default(),
            args: spec.args,
            cwd: Some(cwd.clone()),
            env: spec.env,
            group: None,
            default: false,
            matcher: MatcherKind::None,
            // What tells two terminals of one name apart.
            scope: Some(Scope {
                name: format!("{extension}#{id}"),
                root: cwd,
            }),
        };
        let key = task.key();
        let (bottom, last) = (self.bottom, self.tasks.last.clone());
        self.begin_task(task, None, None, window, cx);
        // A terminal is not what the status bar tells about, and one that was not asked to show
        // does not take the panel.
        self.tasks.last = last;
        if !spec.show {
            self.bottom = bottom;
        }
        match self.tasks.runs.get_mut(&key) {
            Some(run) => run.listener = Some((extension.to_owned(), id)),
            // It could not start, and said so.
            None => system::terminal_event(extension, id, TerminalEvent::Exited(None), cx),
        }
        self.extensions
            .terminals
            .insert((extension.to_owned(), id), key);
        cx.notify();
    }

    /// Types `text` into a terminal of an extension.
    pub(in crate::workspace) fn type_in_extension_terminal(
        &self,
        extension: &str,
        id: u64,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.extensions.terminals.get(&(extension.to_owned(), id)) else {
            return;
        };
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, _| panel.type_in_task(key, text));
        }
    }

    /// Closes a terminal of an extension, ending its program.
    pub(in crate::workspace) fn close_extension_terminal(
        &mut self,
        extension: &str,
        id: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self
            .extensions
            .terminals
            .remove(&(extension.to_owned(), id))
        else {
            return;
        };
        if let Some((terminal, _)) = &self.terminal {
            terminal.update(cx, |panel, cx| panel.close_task_session(&key, cx));
        }
    }

    /// Runs the task `name` for `extension`, which is one of its own or any task of the
    /// project, and tells it how the run ended.
    pub(in crate::workspace) fn run_extension_task(
        &mut self,
        extension: &str,
        name: String,
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own = format!("{}: {name}", extension_name(extension, cx));
        self.read_tasks(window, cx, move |this, window, cx| {
            let found = this
                .found_tasks()
                .into_iter()
                .find(|task| task.label() == own)
                .or_else(|| {
                    this.found_tasks()
                        .into_iter()
                        .find(|task| task.label() == name || task.name == name)
                });
            let Some(task) = found else {
                if let Some(token) = &token {
                    extensions::answer(token, Err(format!("there is no task called `{name}`")), cx);
                }
                return;
            };
            // A script that waits for the answer is told why, and says it in its own words; one
            // that does not gets the notice a task started by hand does.
            if let (Some(reason), Some(token)) = (this.task_blocked(&task, cx), &token) {
                extensions::answer(token, Err(reason), cx);
                return;
            }
            let key = task.key();
            this.start_task(task, window, cx);
            match (this.tasks.runs.get_mut(&key), token) {
                (Some(run), Some(token)) => run.waiters.push(token),
                (None, Some(token)) => {
                    extensions::answer(&token, Err("the task could not start".to_owned()), cx);
                }
                _ => {}
            }
        });
    }
}

/// What a script is told of how a task ended.
pub(super) fn outcome_value(outcome: Outcome) -> Value {
    match outcome {
        Outcome::Succeeded => json!({ "outcome": "succeeded", "code": 0 }),
        Outcome::Failed(code) => json!({ "outcome": "failed", "code": code }),
        Outcome::Stopped => json!({ "outcome": "stopped", "code": null }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_is_told_how_a_task_ended() {
        assert_eq!(outcome_value(Outcome::Succeeded)["outcome"], "succeeded");
        let failed = outcome_value(Outcome::Failed(Some(3)));
        assert_eq!(
            (failed["outcome"].as_str(), failed["code"].as_i64()),
            (Some("failed"), Some(3))
        );
        assert!(outcome_value(Outcome::Stopped)["code"].is_null());
    }
}
