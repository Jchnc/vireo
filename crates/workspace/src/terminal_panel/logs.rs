//! Sessions that show text another part of the program prints, such as what the test provider of
//! an extension wrote during a run.
//!
//! The terminal has no program: what it is typed goes nowhere, so it can be read, selected and
//! searched but not written in. Text is added to it through the [`Feeder`] that opening it gives.

use std::sync::Arc;

use futures::channel::mpsc;
use vireo_terminal::{Feeder, Program, Terminal, TerminalOptions};
use vireo_ui::gpui::{Context, Window};

use super::TerminalPanel;

/// The program of a log: it takes no input and has nothing to end.
struct Silent;

impl Program for Silent {
    fn send(&self, _: &[u8]) {}

    fn resize(&self, _: u16, _: u16) {}

    fn close(&self) {}
}

/// `text` as a terminal prints it: lines end with a return as well as a line feed.
pub(crate) fn printable(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

impl TerminalPanel {
    /// Shows the log `key`, called `title`, in a session of its own with `text` in it, in place
    /// of the one it had, and returns the way to print more. Whether the panel has one is not
    /// the question: the log always gets a session.
    pub(crate) fn open_log(
        &mut self,
        key: &str,
        title: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Feeder {
        let options = TerminalOptions {
            working_dir: None,
            ..self.session_options()
        };
        let (sender, receiver) = mpsc::unbounded();
        let (terminal, feeder) = Terminal::linked(&options, Arc::new(Silent), move |event| {
            let _ = sender.unbounded_send(event);
        });
        feeder.feed(printable(text).as_bytes());
        let mut session = self.seat_session(Ok(terminal), receiver, None, cx);
        session.log = Some(key.to_owned());
        session.label = Some(title.to_owned().into());
        let old = self
            .sessions
            .iter()
            .position(|session| session.log.as_deref() == Some(key));
        let index = if let Some(index) = old {
            if let Some(terminal) = self.sessions[index].terminal.as_mut() {
                terminal.kill();
            }
            self.sessions[index] = session;
            index
        } else {
            self.sessions.push(session);
            self.sessions.len() - 1
        };
        self.active = index;
        self.selecting = false;
        self.refresh_find(true, cx);
        cx.notify();
        feeder
    }

    /// Brings the session of the log `key` forward and gives it the keys; whether there is one.
    pub(crate) fn show_log(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self
            .sessions
            .iter()
            .position(|session| session.log.as_deref() == Some(key))
        else {
            return false;
        };
        self.select_session(index, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_end_with_a_return_as_well_as_a_line_feed() {
        assert_eq!(printable("a\nb\r\nc"), "a\r\nb\r\nc");
        assert_eq!(printable(""), "");
    }
}
