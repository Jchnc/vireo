//! Sessions that run on a host: a shell, or a task, there, shown in a terminal here.
//!
//! The program runs in a channel of the SSH connection. What it prints is passed to the terminal
//! as it comes, and what is typed in the terminal goes back to it, so the terminal behaves as for
//! a program of this machine.
//!
//! A cargo task is the exception: it prints JSON, which is not for a terminal. It runs without a
//! pseudo-terminal, its lines are read here, the text cargo meant for people is shown and the
//! messages are kept in a file for the workspace to read, as the helper that runs such a task on
//! this machine does.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use vireo_remote::{ExecEvent, ExecStream, ProcessInput, Pty, RemoteFs, Wait};
use vireo_terminal::{Feeder, Program, Terminal, TerminalError, TerminalEvent, TerminalOptions};

use crate::tasks::cargo_task;

/// How often the output of the program notices that the terminal was closed.
const POLL: Duration = Duration::from_millis(100);

/// What makes the text after it dim, and plain again.
const DIM: &str = "\u{1b}[2m";
const PLAIN: &str = "\u{1b}[0m";

/// Cargo asked for colors it would not print without a terminal.
const COLORS: (&str, &str) = ("CARGO_TERM_COLOR", "always");

/// Starts what `options` describe on the host of `host`: the command line, or the user's shell,
/// in the folder. With `json` the program is a cargo task that prints JSON, whose messages are
/// kept in that file. `intro` is a note shown above what the program prints.
pub(super) fn start(
    host: &RemoteFs,
    options: &TerminalOptions,
    json: Option<PathBuf>,
    intro: Option<&str>,
    on_event: impl Fn(TerminalEvent) + Send + 'static,
) -> Result<Terminal, TerminalError> {
    if !host.session().allows_exec() {
        return Err(TerminalError::Spawn(io::Error::other(format!(
            "{} only transfers files, so nothing can run there. Connect with an SSH connection \
             instead of SFTP to get a terminal on the host",
            host.session().host().alias
        ))));
    }
    let directory = options
        .working_dir
        .as_deref()
        .and_then(|dir| host.to_remote(dir))
        .ok_or_else(|| TerminalError::Spawn(io::Error::other("the folder is not on the host")))?;
    let mut environment = options.env.clone();
    let pty = if json.is_some() {
        environment.push((COLORS.0.to_owned(), COLORS.1.to_owned()));
        None
    } else {
        Some(Pty::xterm(options.columns, options.rows))
    };
    let process =
        host.session()
            .spawn_in(&directory, &environment, options.command.as_deref(), pty);
    let closed = Arc::new(AtomicBool::new(false));
    let program = Arc::new(OnHost {
        input: process.input,
        closed: Arc::clone(&closed),
    });
    let (terminal, feeder) = Terminal::linked(options, program, on_event);
    if let Some(intro) = intro {
        // Dimmed, so that it reads as the window speaking and not the shell.
        feeder.feed(format!("{DIM}{intro}{PLAIN}\r\n").as_bytes());
    }
    let events = process.events;
    std::thread::Builder::new()
        .name("vireo-host-terminal".to_owned())
        .spawn(move || pump(&events, &feeder, json.as_deref(), &closed))
        .map_err(TerminalError::Spawn)?;
    Ok(terminal)
}

/// The program of a terminal on the host.
struct OnHost {
    input: ProcessInput,
    /// The terminal is closed: nobody reads what the program prints.
    closed: Arc<AtomicBool>,
}

impl Program for OnHost {
    fn send(&self, bytes: &[u8]) {
        // A program that ended takes no more input.
        let _ = self.input.send(bytes);
    }

    fn resize(&self, columns: u16, rows: u16) {
        self.input.resize(columns, rows);
    }

    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        self.input.close();
    }
}

/// Shows what the program prints until it ends or the terminal is closed.
fn pump(events: &ExecStream, feeder: &Feeder, json: Option<&Path>, closed: &AtomicBool) {
    let mut screen = Screen {
        feeder,
        // Without a pseudo-terminal the program ends its lines with a bare line feed.
        translate: json.is_some(),
    };
    let mut lines = json.map(Lines::new);
    let mut code = None;
    while !closed.load(Ordering::Acquire) {
        match events.next(POLL) {
            Ok(ExecEvent::Stdout(bytes)) => match lines.as_mut() {
                Some(lines) => lines.push(&bytes, &mut screen),
                None => feeder.feed(&bytes),
            },
            Ok(ExecEvent::Stderr(bytes)) => {
                let _ = screen.write_all(&bytes);
            }
            Ok(ExecEvent::Exit(status)) => {
                code = status.and_then(|status| i32::try_from(status).ok());
            }
            Err(Wait::Quiet) => {}
            Err(Wait::Finished) => {
                if let Some(lines) = lines.as_mut() {
                    lines.finish(&mut screen);
                }
                feeder.exited(code);
                return;
            }
        }
    }
    // The terminal closed itself, which told its owner.
}

/// Writes to the screen of the terminal, breaking lines the way a terminal does.
struct Screen<'a> {
    feeder: &'a Feeder,
    translate: bool,
}

impl Write for Screen<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.translate {
            self.feeder.feed(&crlf(bytes));
        } else {
            self.feeder.feed(bytes);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `bytes` with every line feed that is not after a carriage return made into both.
fn crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 8);
    let mut previous = 0;
    for &byte in bytes {
        if byte == b'\n' && previous != b'\r' {
            out.push(b'\r');
        }
        out.push(byte);
        previous = byte;
    }
    out
}

/// The longest line that is kept while waiting for its end. A program on a host chooses what it
/// prints, and a line that never ends would otherwise be kept until the memory ran out.
const MAX_LINE: usize = 1 << 20;

/// Adds `bytes` to `pending`, the start of a line that has not ended, and returns the lines that
/// are complete. A line that grows past [`MAX_LINE`] is returned cut there, as if it had ended.
fn split_lines(pending: &mut Vec<u8>, bytes: &[u8]) -> Vec<Vec<u8>> {
    pending.extend_from_slice(bytes);
    let mut lines = Vec::new();
    while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
        lines.push(pending.drain(..=end).collect());
    }
    if pending.len() > MAX_LINE {
        lines.push(std::mem::take(pending));
    }
    lines
}

/// The lines cargo printed, cut out of the bytes as they arrive.
struct Lines {
    pending: Vec<u8>,
    /// Where the messages are kept, once there is one.
    kept: Option<File>,
}

impl Lines {
    fn new(path: &Path) -> Self {
        Self {
            pending: Vec::new(),
            kept: OpenOptions::new().create(true).append(true).open(path).ok(),
        }
    }

    fn push(&mut self, bytes: &[u8], screen: &mut Screen<'_>) {
        for line in split_lines(&mut self.pending, bytes) {
            let _ = cargo_task::show(&line, self.kept.as_mut(), screen);
        }
    }

    /// Shows what was printed without a line break at its end.
    fn finish(&mut self, screen: &mut Screen<'_>) {
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            let _ = cargo_task::show(&line, self.kept.as_mut(), screen);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    /// A program that does nothing with what it is sent.
    struct Deaf;

    impl Program for Deaf {
        fn send(&self, _: &[u8]) {}

        fn resize(&self, _: u16, _: u16) {}

        fn close(&self) {}
    }

    /// A terminal and the events a program on a host would have sent for it.
    fn shown(
        events: Vec<ExecEvent>,
        json: Option<&Path>,
    ) -> (Terminal, std::sync::mpsc::Receiver<TerminalEvent>) {
        let (reported, seen) = std::sync::mpsc::channel();
        let (terminal, feeder) = Terminal::linked(
            &TerminalOptions {
                columns: 60,
                rows: 8,
                ..TerminalOptions::default()
            },
            Arc::new(Deaf),
            move |event| {
                let _ = reported.send(event);
            },
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        for event in events {
            sender.send(event).unwrap();
        }
        drop(sender);
        let stream = ExecStream::from_channel(receiver);
        pump(&stream, &feeder, json, &AtomicBool::new(false));
        (terminal, seen)
    }

    fn out(text: &str) -> ExecEvent {
        ExecEvent::Stdout(text.as_bytes().to_vec())
    }

    #[test]
    fn what_a_program_on_a_pseudo_terminal_prints_is_shown_as_it_is_and_its_end_reported() {
        let (terminal, seen) = shown(vec![out("one\r\ntwo\r\n"), ExecEvent::Exit(Some(2))], None);
        let screen = terminal.snapshot().text();
        assert!(screen.contains("one") && screen.contains("two"), "{screen}");
        assert_eq!(terminal.process_exited(), Some(2));
        assert!(
            seen.try_iter()
                .any(|event| event == TerminalEvent::Exited(Some(2)))
        );
    }

    #[test]
    fn cargos_json_is_kept_for_reading_and_its_text_is_shown_for_people() {
        let dir = tempfile::tempdir().expect("temp dir");
        let kept = dir.path().join("messages.jsonl");
        let message = r#"{"reason":"compiler-message","package_id":"app 0.1.0","message":{"rendered":"warning: unused variable\n --> src/main.rs:2:9\n","level":"warning"}}"#;
        let (terminal, _) = shown(
            vec![
                out("plain output of a build script\n"),
                // A message arrives in pieces, as network reads cut it.
                out(&message[..40]),
                out(&format!("{}\n", &message[40..])),
                out(r#"{"reason":"build-finished","success":true}"#),
                out("\n"),
                ExecEvent::Stderr(b"   Compiling app v0.1.0\n".to_vec()),
                ExecEvent::Exit(Some(0)),
            ],
            Some(&kept),
        );

        let screen = terminal.snapshot().text();
        assert!(
            screen.contains("plain output of a build script"),
            "{screen}"
        );
        assert!(screen.contains("warning: unused variable"), "{screen}");
        assert!(screen.contains("Compiling app"), "{screen}");
        assert!(!screen.contains("compiler-message"), "{screen}");
        // Lines start at the left edge: the program printed bare line feeds.
        let lines: Vec<String> = screen
            .lines()
            .map(|line| line.trim_end().to_owned())
            .collect();
        assert!(
            lines.iter().any(|line| line == "warning: unused variable"),
            "{lines:?}"
        );
        assert_eq!(std::fs::read_to_string(&kept).unwrap().trim_end(), message);
        assert_eq!(terminal.process_exited(), Some(0));
    }

    #[test]
    fn a_program_that_vanishes_without_a_code_is_reported_without_one() {
        let (terminal, _) = shown(vec![out("half a line")], None);
        assert_eq!(terminal.process_exited(), Some(-1));
    }

    #[test]
    fn a_line_that_never_ends_is_not_kept_without_limit() {
        let mut pending = Vec::new();
        assert_eq!(split_lines(&mut pending, b"a\nb"), [b"a\n".to_vec()]);
        assert_eq!(pending, b"b");
        let chunk = vec![b'x'; MAX_LINE / 4];
        let mut cut = 0;
        for _ in 0..16 {
            cut += split_lines(&mut pending, &chunk).len();
            assert!(pending.len() <= MAX_LINE);
        }
        assert!(cut >= 3);
    }

    #[test]
    fn a_line_feed_alone_becomes_the_pair_a_terminal_needs() {
        assert_eq!(crlf(b"a\nb\r\nc\n"), b"a\r\nb\r\nc\r\n");
        assert_eq!(crlf(b"\n"), b"\r\n");
        assert_eq!(crlf(b""), b"");
    }
}
