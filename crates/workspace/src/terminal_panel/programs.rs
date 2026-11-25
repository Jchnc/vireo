//! Sessions that run a program a debugger asked for: the command is run by the shell in a
//! session of its own, which shows what the program prints and takes what is typed to it.

use std::path::Path;

use vireo_terminal::{ShellKind, shell_kind};
use vireo_ui::gpui::Context;

use super::TerminalPanel;

/// The line that makes a shell of `kind` run the program `args` begin with, given the rest.
fn command_line(kind: ShellKind, args: &[String]) -> String {
    let mut words = args.iter();
    let mut line = words
        .next()
        .map_or_else(String::new, |program| kind.program(program));
    for word in words {
        line.push(' ');
        line.push_str(&kind.quote(word));
    }
    line
}

impl TerminalPanel {
    /// Runs the program `args` in `cwd`, with `env` added to the environment, in a session of
    /// its own called `title`, and shows it. Gives the id of the session.
    pub(crate) fn run_program(
        &mut self,
        title: &str,
        cwd: &Path,
        args: &[String],
        env: &[(String, String)],
        cx: &mut Context<Self>,
    ) -> u64 {
        let mut options = self.session_options();
        options.working_dir = Some(cwd.to_path_buf());
        options.env = env.to_vec();
        options.command = Some(command_line(shell_kind(&options), args));
        let mut session = self.spawn_with(&options, cx);
        session.label = Some(title.to_owned().into());
        let id = session.id;
        self.sessions.push(session);
        self.active = self.sessions.len() - 1;
        self.selecting = false;
        self.refresh_find(true, cx);
        cx.notify();
        id
    }

    /// Ends the program of the session `id`, if it still runs; the session stays, to be read.
    pub(crate) fn end_program(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(session) = self.sessions.iter_mut().find(|session| session.id == id) else {
            return;
        };
        if let Some(terminal) = session.terminal.as_mut()
            && !session.exited
        {
            terminal.kill();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_program_is_run_with_each_word_quoted_for_the_shell() {
        let node = r"C:\Program Files\nodejs\node.exe";
        let args = words(&[node, "--require", "a b.js"]);

        assert_eq!(
            command_line(ShellKind::PowerShell, &args),
            r"& 'C:\Program Files\nodejs\node.exe' --require 'a b.js'"
        );
        assert_eq!(
            command_line(ShellKind::Cmd, &args),
            r#""C:\Program Files\nodejs\node.exe" --require "a b.js""#
        );
        assert_eq!(
            command_line(ShellKind::Posix, &words(&["node", "it's.js"])),
            r"node 'it'\''s.js'"
        );
    }
}
