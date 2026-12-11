//! Terminals whose program runs somewhere else.
//!
//! A [`Terminal`](crate::Terminal) made with
//! [`linked`](crate::Terminal::linked) has no pseudo-terminal of its own. What
//! it is typed is sent to the [`Program`], and what the program prints is
//! given to the [`Feeder`] that came with it, by whatever carries the program
//! to the terminal: an SSH channel, for a program on another machine.

use std::sync::{Arc, Mutex};

use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Processor;

use crate::blocks::{Tap, Tracker};
use crate::listener::{Proxy, Shared, TerminalEvent, lock};

/// The program a linked terminal shows: where its input goes, and how it is told about its
/// window.
pub trait Program: Send + Sync + 'static {
    /// Sends what was typed, pasted or answered to the program.
    fn send(&self, bytes: &[u8]);

    /// Tells the program the size of the terminal changes.
    fn resize(&self, columns: u16, rows: u16);

    /// Ends the program; the terminal is closed or done with it.
    fn close(&self);
}

/// What turns the bytes of a program that is not read by the loop of a pseudo-terminal into the
/// screen of a terminal.
pub(crate) struct Stream {
    parser: Box<Processor>,
    tap: Tap,
}

impl Stream {
    pub(crate) fn new(tracker: Arc<Mutex<Tracker>>, nonce: Option<String>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            parser: Box::default(),
            tap: Tap::new(tracker, nonce),
        }))
    }
}

/// The way to give a linked terminal what its program prints. Cloning shares the terminal.
#[derive(Clone)]
pub struct Feeder {
    pub(crate) term: Arc<FairMutex<Term<Proxy>>>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) stream: Arc<Mutex<Stream>>,
}

impl Feeder {
    /// Shows what the program printed, as the screen of a terminal does.
    pub fn feed(&self, bytes: &[u8]) {
        feed(&self.term, &self.stream, bytes);
    }

    /// Records that the program ended with `code`, when it had one, and tells the owner of the
    /// terminal, once.
    pub fn exited(&self, code: Option<i32>) {
        if self.shared.mark_exited(code) {
            self.shared.emit(TerminalEvent::Exited(code));
        }
    }
}

/// Runs `bytes` through the parser into the screen.
pub(crate) fn feed(term: &FairMutex<Term<Proxy>>, stream: &Mutex<Stream>, bytes: &[u8]) {
    let mut stream = lock(stream);
    let stream = &mut *stream;
    let mut term = term.lock();
    stream.tap.run(&mut stream.parser, &mut term, bytes);
}
