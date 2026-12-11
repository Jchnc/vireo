//! What an adapter asks of the editor besides the commands of the user: another session for a
//! program it started, and a terminal to run the program in.

use std::path::PathBuf;
use std::rc::Rc;

use serde_json::json;
use vireo_dap::protocol::{RunInTerminalArguments, StartDebuggingArguments};
use vireo_dap::{Client, DapError, Events, Reverse};
use vireo_extensions::Permission;
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::session::{At, Opened, Session};
use crate::bottom_tabs::Tab;
use crate::debug_console::Tone;
use crate::quick_input::{QuickInputOptions, QuickItem};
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
    /// typed to. What an adapter asks for is not what the user chose to run, so it is run only
    /// when the extension the adapter belongs to may run programs, and, when the adapter is on
    /// another computer, when the user says so.
    pub(super) fn debug_run_in_terminal(
        &mut self,
        at: At,
        request: Reverse<RunInTerminalArguments>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if request.arguments.args.is_empty() || self.debug.session.is_none() {
            request.fail("there is no program to run");
            return;
        }
        let owner = self
            .debug
            .session
            .as_ref()
            .and_then(Session::owner)
            .map(str::to_owned);
        let owner_may_run = owner
            .as_deref()
            .map(|owner| crate::extensions::has_permission(owner, Permission::Process, cx));
        let elsewhere = self
            .client_of(at)
            .is_some_and(|client| client.is_elsewhere());
        match program_rule(owner_may_run, elsewhere) {
            ProgramRule::Run => self.run_in_terminal(&request, window, cx),
            ProgramRule::Ask => self.confirm_remote_program(request, window, cx),
            ProgramRule::Refuse => {
                let name = owner.map_or_else(String::new, |owner| {
                    crate::extensions::extension_name_of(&owner, cx)
                });
                let reason = format!(
                    "{name} was not allowed to run programs, so its debugger cannot start one."
                );
                request.fail(&reason);
                self.debug
                    .console
                    .update(cx, |console, cx| console.print(&reason, Tone::Failure, cx));
            }
        }
    }

    /// Asks whether a program that an adapter on another computer wants run here may be.
    fn confirm_remote_program(
        &mut self,
        request: Reverse<RunInTerminalArguments>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = Rc::new(request);
        let items = vec![
            QuickItem {
                label: "Run it".into(),
                detail: command_preview(&request.arguments.args).into(),
                ..QuickItem::default()
            },
            QuickItem {
                label: "Do not run it".into(),
                ..QuickItem::default()
            },
        ];
        let options = QuickInputOptions {
            title: Some("The debug adapter on another computer asks to run a program here".into()),
            placeholder: "Run it only if you started this debug session on purpose".into(),
            items,
            highlighted: Some(1),
            ..QuickInputOptions::default()
        };
        let declined = request.clone();
        self.show_quick_input_or(
            options,
            window,
            cx,
            move |this, _, item, _, window, cx| {
                if item == Some(0) {
                    this.run_in_terminal(&request, window, cx);
                } else {
                    request.fail("the user did not allow it");
                }
            },
            move |_, _, _| declined.fail("the user did not allow it"),
        );
    }

    /// Runs the program of `request` by the shell, in a session of the terminal of its own.
    fn run_in_terminal(
        &mut self,
        request: &Reverse<RunInTerminalArguments>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let arguments = &request.arguments;
        if self.debug.session.is_none() {
            request.fail("the session ended");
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

/// What is done about a program an adapter asks to have run.
#[derive(Debug, PartialEq, Eq)]
enum ProgramRule {
    /// It is run.
    Run,
    /// The user is asked first.
    Ask,
    /// It is not run.
    Refuse,
}

/// The rule for a program that an adapter asks for. `owner_may_run` is whether the extension the
/// adapter belongs to may run programs, and `None` for an adapter that is not an extension's;
/// `elsewhere` is whether the adapter is on another computer.
fn program_rule(owner_may_run: Option<bool>, elsewhere: bool) -> ProgramRule {
    match (owner_may_run, elsewhere) {
        (Some(false), _) => ProgramRule::Refuse,
        (_, true) => ProgramRule::Ask,
        _ => ProgramRule::Run,
    }
}

/// How many characters of a command line the question about it shows.
const COMMAND_PREVIEW_CHARS: usize = 160;

/// The command line an adapter asks to run, on one line and cut short, for the question that
/// asks whether it may.
fn command_preview(args: &[String]) -> String {
    let line: String = args
        .join(" ")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match line.char_indices().nth(COMMAND_PREVIEW_CHARS) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::{COMMAND_PREVIEW_CHARS, ProgramRule, command_preview, program_rule};

    #[test]
    fn an_extension_that_may_not_run_programs_has_none_run_for_it() {
        for elsewhere in [false, true] {
            assert_eq!(
                program_rule(Some(false), elsewhere),
                ProgramRule::Refuse,
                "elsewhere: {elsewhere}"
            );
        }
    }

    #[test]
    fn a_program_an_adapter_on_another_computer_asks_for_is_asked_about() {
        assert_eq!(program_rule(None, true), ProgramRule::Ask);
        assert_eq!(program_rule(Some(true), true), ProgramRule::Ask);
    }

    #[test]
    fn a_program_a_local_adapter_asks_for_is_run() {
        assert_eq!(program_rule(None, false), ProgramRule::Run);
        assert_eq!(program_rule(Some(true), false), ProgramRule::Run);
    }

    #[test]
    fn the_command_to_confirm_is_one_line() {
        let args = ["sh", "-c", "echo a\necho b"].map(str::to_owned);
        assert_eq!(command_preview(&args), "sh -c echo a echo b");
    }

    #[test]
    fn a_long_command_is_cut_short() {
        let args = ["x".repeat(COMMAND_PREVIEW_CHARS + 40)];
        let shown = command_preview(&args);
        assert_eq!(shown.chars().count(), COMMAND_PREVIEW_CHARS + 1);
        assert!(shown.ends_with('…'));
    }
}
