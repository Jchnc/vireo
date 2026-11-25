//! What an adapter asks of the editor besides the commands of the user: another session for a
//! program it started, and a terminal to run the program in.

use std::path::PathBuf;

use serde_json::json;
use vireo_dap::protocol::{RunInTerminalArguments, StartDebuggingArguments};
use vireo_dap::{Client, DapError, Events, Reverse};
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::session::{At, Opened};
use crate::bottom_tabs::Tab;
use crate::debug_console::Tone;
use crate::workspace::Workspace;

impl Workspace {
    /// The adapter asks for a session of its own for a program it started: another connection
    /// to it is opened, and the program is debugged there as a target of the session.
    pub(super) fn debug_start_child(
        &mut self,
        at: At,
        request: Reverse<StartDebuggingArguments>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(parent) = self.client_of(at) else {
            request.fail("the session ended");
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let opened = cx
                .background_spawn(async move { parent.open_session(None) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_child_opened(at.session, &request, opened, window, cx);
            });
        })
        .detach();
    }

    /// The connection for a session the adapter asked for is open, or could not be.
    fn debug_child_opened(
        &mut self,
        session: u64,
        request: &Reverse<StartDebuggingArguments>,
        opened: Result<(Client, Events), DapError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connected = match opened {
            Ok(connected) => connected,
            Err(error) => {
                request.fail(&error.to_string());
                let text = error.to_string();
                self.debug
                    .console
                    .update(cx, |console, cx| console.print(&text, Tone::Failure, cx));
                return;
            }
        };
        let breakpoints = self.debug.breakpoints.clone();
        let plan = self
            .session_mut(session)
            .map(|known| known.child_plan(&request.arguments, breakpoints));
        let Some(plan) = plan else {
            // The session ended while the connection was opened.
            request.fail("the session ended");
            connected.0.close(true);
            return;
        };
        request.succeed(json!({}));
        let name = request.arguments.name().unwrap_or("Session").to_owned();
        let opened = Opened {
            name,
            connected,
            plan,
            tasks: Vec::new(),
        };
        self.start_target(session, opened, window, cx);
    }

    /// The adapter asks for the program to be run in a terminal of the window, where it can be
    /// typed to: it is run by the shell, in a session of the terminal of its own.
    pub(super) fn debug_run_in_terminal(
        &mut self,
        request: &Reverse<RunInTerminalArguments>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let arguments = &request.arguments;
        if arguments.args.is_empty() || self.debug.session.is_none() {
            request.fail("there is no program to run");
            return;
        }
        self.ensure_terminal(window, cx);
        let Some((terminal, _)) = &self.terminal else {
            request.fail("the window has no terminal");
            return;
        };
        let title = arguments
            .title
            .clone()
            .unwrap_or_else(|| "Debug".to_owned());
        let cwd = if arguments.cwd.is_empty() {
            self.debug.running_in.clone().unwrap_or_default()
        } else {
            PathBuf::from(&arguments.cwd)
        };
        // A variable the adapter sets to null is one it takes away, which a shell's
        // environment is not told.
        let env: Vec<(String, String)> = arguments
            .env
            .iter()
            .flatten()
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
            .collect();
        let id = terminal.update(cx, |panel, cx| {
            panel.run_program(&title, &cwd, &arguments.args, &env, cx)
        });
        if let Some(session) = &mut self.debug.session {
            session.terminals.push(id);
        }
        // Where the program prints, without taking the focus.
        self.bottom = Some(Tab::Terminal);
        request.succeed(json!({}));
        cx.notify();
    }

    /// Ends the programs that were run in the terminal for a session.
    pub(super) fn end_programs(&mut self, programs: &[u64], cx: &mut Context<Self>) {
        let Some((terminal, _)) = &self.terminal else {
            return;
        };
        terminal.update(cx, |panel, cx| {
            for program in programs {
                panel.end_program(*program, cx);
            }
        });
    }
}
