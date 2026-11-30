//! Sessions that run tasks: a command in a terminal of its own, whose output
//! is read for problems as it arrives.
//!
//! The panel only reads and reports; the workspace owns what the lines mean.
//! Lines go out as [`TerminalPanelEvent::TaskOutput`] while the task runs and
//! its end as [`TerminalPanelEvent::TaskExited`], once.

use std::path::{Path, PathBuf};
use std::time::Duration;

use vireo_terminal::{OutputReader, ShellKind, Terminal, TerminalOptions, shell_kind};
use vireo_ui::gpui::{Context, SharedString, Task as Spawned, Window};

use super::{Session, TerminalPanel, TerminalPanelEvent};
use crate::tasks::Task;

/// How long output may gather before it is read, so that a burst is read
/// once.
const READ_DELAY: Duration = Duration::from_millis(40);
/// Rows read at a time, so that a flood of output is taken in steps.
const READ_ROWS: usize = 2000;

/// Whether the task's process still runs.
#[derive(Clone, Copy)]
enum Process {
    Running,
    /// Ended, with its exit code when known.
    Exited(Option<i32>),
}

/// What a session's terminal reported.
#[derive(Clone, Copy)]
pub(super) enum Happened {
    /// Output arrived.
    Output,
    /// The process ended.
    Exited(Option<i32>),
}

/// The task a session runs, and how far its output has been read.
pub(super) struct TaskSession {
    pub task: Task,
    reader: OutputReader,
    /// A read that is due.
    due: Option<Spawned<()>>,
    process: Process,
    /// Whether the end was passed on.
    reported: bool,
}

impl TaskSession {
    fn new(task: Task, reader: OutputReader) -> Self {
        Self {
            task,
            reader,
            due: None,
            process: Process::Running,
            reported: false,
        }
    }
}

/// What the footer of an ended task session says.
pub(super) fn exit_notice(task: &TaskSession, session: &Session) -> SharedString {
    let name = task.task.label();
    let ended = match (&session.failure, session.exit_code) {
        (Some(failure), _) => format!("{name} could not start: {failure}."),
        (None, Some(0)) => format!("{name} finished."),
        (None, Some(code)) => format!("{name} failed with exit code {code}."),
        (None, None) => format!("{name} was stopped."),
    };
    format!("{ended} Press Enter to run it again.").into()
}

impl TerminalPanel {
    /// Runs `task` in `cwd`, in the session an earlier run of it has, or in
    /// a new one, and shows that session. A run still going is replaced.
    /// `clear` empties the session first instead of keeping its output. A cargo task on a host
    /// keeps its JSON messages in the file `json`.
    pub(crate) fn run_task(
        &mut self,
        task: Task,
        cwd: &Path,
        clear: bool,
        json: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let options = self.task_options(&task, cwd);
        let key = task.key();
        let existing = self.sessions.iter().position(|session| {
            session
                .task
                .as_ref()
                .is_some_and(|run| run.task.key() == key)
        });
        let index = if let Some(index) = existing {
            self.start_again(index, task, &options, clear, json, cx);
            index
        } else {
            let mut session = self.spawn_session(&options, json, None, cx);
            session.task = Some(TaskSession::new(task, OutputReader::default()));
            self.sessions.push(session);
            self.sessions.len() - 1
        };
        self.active = index;
        self.selecting = false;
        self.refresh_find(true, cx);
        self.report_unstarted(index, cx);
        cx.notify();
    }

    /// How a task's shell starts: the user's shell, running the command line.
    fn task_options(&self, task: &Task, cwd: &Path) -> TerminalOptions {
        let mut options = self.session_options();
        options.working_dir = Some(cwd.to_path_buf());
        options.env.clone_from(&task.env);
        // The shell of a host is POSIX, whatever the one of this machine is.
        // A task without a command is the shell itself, which a script types into.
        options.command = (!task.command.is_empty()).then(|| {
            if self.host_for(&options).is_some() {
                task.command_line(ShellKind::Posix)
            } else {
                task.launch_line(shell_kind(&options), cwd)
            }
        });
        options
    }

    /// Starts the command again in the session at `index`.
    fn start_again(
        &mut self,
        index: usize,
        task: Task,
        options: &TerminalOptions,
        clear: bool,
        json: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        // A program on a host is started over, as there is no shell here to start again.
        let linked = self.sessions[index]
            .terminal
            .as_ref()
            .is_some_and(Terminal::is_linked);
        if linked || self.host_for(options).is_some() {
            if let Some(terminal) = self.sessions[index].terminal.as_mut() {
                terminal.kill();
            }
            let mut session = self.spawn_session(options, json, None, cx);
            session.task = Some(TaskSession::new(task, OutputReader::default()));
            self.sessions[index] = session;
            return;
        }
        let respawned = self.sessions[index].terminal.as_mut().map(|terminal| {
            terminal
                .respawn(options, clear)
                .map(|()| terminal.output_reader())
        });
        let Some(respawned) = respawned else {
            // The shell never started: a new one takes the place.
            let mut session = self.spawn_with(options, cx);
            session.task = Some(TaskSession::new(task, OutputReader::default()));
            self.sessions[index] = session;
            return;
        };
        let session = &mut self.sessions[index];
        session.exited = false;
        session.exit_code = None;
        session.failure = None;
        session.title = None;
        match respawned {
            Ok(reader) => session.task = Some(TaskSession::new(task, reader)),
            Err(err) => {
                tracing::warn!("cannot start the task: {err}");
                session.failure = Some(err.to_string());
                session.exited = true;
                session.task = Some(TaskSession::new(task, OutputReader::default()));
            }
        }
    }

    /// A task whose shell could not start has no end to wait for: it ended.
    fn report_unstarted(&mut self, index: usize, cx: &mut Context<Self>) {
        let session = &mut self.sessions[index];
        let unstarted = session.terminal.is_none() || session.failure.is_some();
        if let Some(task) = session.task.as_mut()
            && unstarted
            && !task.reported
        {
            task.reported = true;
            cx.emit(TerminalPanelEvent::TaskExited {
                key: task.task.key(),
                code: None,
            });
        }
    }

    /// Closes the sessions that run tasks, ending the processes still going in them. The
    /// shells the user started stay.
    pub(crate) fn close_task_sessions(&mut self, cx: &mut Context<Self>) {
        let tasks: Vec<usize> = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, session)| session.task.is_some())
            .map(|(index, _)| index)
            .collect();
        // From the last, so that each index still stands for its session.
        for index in tasks.into_iter().rev() {
            self.close_session(index, cx);
        }
    }

    /// Types `text` into the session of the task `key`, a line break pressing Enter; whether
    /// there is one still running.
    pub(crate) fn type_in_task(&self, key: &str, text: &str) -> bool {
        let session = self.sessions.iter().find(|session| {
            session
                .task
                .as_ref()
                .is_some_and(|run| run.task.key() == key)
        });
        match session.and_then(|session| session.terminal.as_ref().filter(|_| !session.exited)) {
            Some(terminal) => {
                terminal.write(text.replace("\r\n", "\n").replace('\n', "\r").as_bytes());
                true
            }
            None => false,
        }
    }

    /// Closes the session of the task `key`, ending its process.
    pub(crate) fn close_task_session(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(index) = self.sessions.iter().position(|session| {
            session
                .task
                .as_ref()
                .is_some_and(|run| run.task.key() == key)
        }) else {
            return;
        };
        self.close_session(index, cx);
    }

    /// Ends the process of the task `key`; whether one was running.
    pub(crate) fn terminate_task(&mut self, key: &str) -> bool {
        let Some(session) = self.sessions.iter_mut().find(|session| {
            session
                .task
                .as_ref()
                .is_some_and(|run| run.task.key() == key)
        }) else {
            return false;
        };
        match session.terminal.as_mut() {
            Some(terminal) if !session.exited => {
                terminal.kill();
                true
            }
            _ => false,
        }
    }

    /// Shows the session of the task `key` and focuses it; whether there is
    /// one.
    pub(crate) fn show_task(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.sessions.iter().position(|session| {
            session
                .task
                .as_ref()
                .is_some_and(|run| run.task.key() == key)
        }) else {
            return false;
        };
        self.select_session(index, window, cx);
        true
    }

    /// The key of the task the shown session runs.
    pub(super) fn shown_task(&self) -> Option<String> {
        self.session()?.task.as_ref().map(|run| run.task.key())
    }

    /// Something happened in the session `id`: a read is due shortly.
    pub(super) fn task_event(&mut self, id: u64, happened: Happened, cx: &mut Context<Self>) {
        let Some(task) = self
            .sessions
            .iter_mut()
            .find(|session| session.id == id)
            .and_then(|session| session.task.as_mut())
        else {
            return;
        };
        if let Happened::Exited(code) = happened {
            task.process = Process::Exited(code);
        }
        let delay = match task.process {
            Process::Running => READ_DELAY,
            Process::Exited(_) => Duration::ZERO,
        };
        self.schedule_read(id, delay, cx);
    }

    fn schedule_read(&mut self, id: u64, delay: Duration, cx: &mut Context<Self>) {
        let Some(task) = self
            .sessions
            .iter_mut()
            .find(|session| session.id == id)
            .and_then(|session| session.task.as_mut())
        else {
            return;
        };
        if task.due.is_some() {
            return;
        }
        task.due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| this.read_task(id, cx));
        }));
    }

    /// Takes the lines the task printed since the last read, and passes on
    /// its end once everything it printed has been taken.
    fn read_task(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) else {
            return;
        };
        let (Some(task), Some(terminal)) = (session.task.as_mut(), session.terminal.as_ref())
        else {
            return;
        };
        task.due = None;
        let exit = match task.process {
            Process::Running => None,
            Process::Exited(code) => Some(code),
        };
        let output = terminal.read_output(&mut task.reader, READ_ROWS, exit.is_some());
        let key = task.task.key();
        let more = output.more;
        let ended = exit.filter(|_| !more && !task.reported);
        task.reported |= ended.is_some();
        if !output.lines.is_empty() || output.restarted {
            cx.emit(TerminalPanelEvent::TaskOutput {
                key: key.clone(),
                lines: output.lines,
                restarted: output.restarted,
            });
        }
        if let Some(code) = ended {
            cx.emit(TerminalPanelEvent::TaskExited { key, code });
        }
        if more {
            self.schedule_read(id, Duration::ZERO, cx);
        }
    }

    /// A session was closed: a task still running in it ends there.
    pub(super) fn task_closed(session: &Session, cx: &mut Context<Self>) {
        if let Some(task) = &session.task
            && !task.reported
        {
            cx.emit(TerminalPanelEvent::TaskClosed {
                key: task.task.key(),
            });
        }
    }
}
