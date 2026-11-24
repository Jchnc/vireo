//! Programs on the host that are talked to while they run.
//!
//! Language servers read their requests from standard input and a terminal
//! types into a shell, so besides the output a [`Process`] has an input that
//! takes bytes, ends them and, for a program on a pseudo-terminal, changes
//! the size of its window.

use std::io::{self, Write};
use std::sync::mpsc::Sender;
use std::time::Duration;

use futures::channel::oneshot;
use russh::ChannelMsg;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::error::RemoteError;
use crate::exec::{Collected, ExecEvent, ExecStream};
use crate::runtime;
use crate::session::{Session, ssh_error};
use crate::shell::{posix, quote, with_usual_places};

/// How long [`Process::run`] waits for a program that does not end. Network
/// operations such as `git push` can take a while.
const RUN_LIMIT: Duration = Duration::from_hours(1);

/// What a program on a pseudo-terminal is told about its terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pty {
    /// The terminal type, which sets `TERM` on the host.
    pub term: String,
    /// Width in cells.
    pub columns: u16,
    /// Height in cells.
    pub rows: u16,
}

impl Pty {
    /// An `xterm-256color` terminal of `columns` by `rows`.
    pub fn xterm(columns: u16, rows: u16) -> Self {
        Self {
            term: "xterm-256color".to_owned(),
            columns,
            rows,
        }
    }
}

/// What the program is sent.
enum Input {
    Data(Vec<u8>),
    /// No more input: the program reads the end of its standard input.
    Eof,
    Resize {
        columns: u16,
        rows: u16,
    },
}

/// A running program: what it prints, and a way to talk to it. Dropping both
/// ends the program's channel.
pub struct Process {
    /// Everything the program does, in order.
    pub events: ExecStream,
    /// Where its standard input, or its terminal, is written.
    pub input: ProcessInput,
}

/// The way to a running program's standard input. Cloning shares it.
#[derive(Clone)]
pub struct ProcessInput {
    sender: UnboundedSender<Input>,
}

impl ProcessInput {
    /// Sends `bytes` to the program. Returns at once; the bytes are written
    /// in the order they were given.
    ///
    /// # Errors
    /// Fails when the program has ended.
    pub fn send(&self, bytes: &[u8]) -> io::Result<()> {
        self.put(Input::Data(bytes.to_vec()))
    }

    /// Tells the program its input has ended, as closing a pipe does.
    pub fn close(&self) {
        // A program that ended needs no goodbye.
        let _ = self.put(Input::Eof);
    }

    /// Tells a program on a pseudo-terminal the size of its window.
    pub fn resize(&self, columns: u16, rows: u16) {
        let _ = self.put(Input::Resize { columns, rows });
    }

    fn put(&self, input: Input) -> io::Result<()> {
        self.sender
            .send(input)
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))
    }
}

impl Write for ProcessInput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.send(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Process {
    /// Gives the program `input`, ends its input and reads what it prints to
    /// its end. Blocks; call it off the interface thread.
    ///
    /// # Errors
    /// Fails when the program does not end within an hour.
    pub fn run(self, input: &[u8]) -> Result<Collected, RemoteError> {
        self.run_within(input, RUN_LIMIT)
            .ok_or(RemoteError::Timeout)
    }

    /// Like [`run`](Self::run), giving up on a program that does not end within `limit`:
    /// `None`, and the program is let go of.
    pub fn run_within(self, input: &[u8], limit: Duration) -> Option<Collected> {
        let Self {
            events,
            input: pipe,
        } = self;
        if !input.is_empty() {
            // A program that stopped early says why on its error output,
            // which is read below.
            let _ = pipe.send(input);
        }
        pipe.close();
        let collected = events.collect(limit);
        drop(pipe);
        collected
    }
}

impl Session {
    /// Runs `script`, or the user's login shell when there is none, in `directory` with the
    /// `environment` added. `directory` is a POSIX path of the host. The script is run by `sh`,
    /// so it is written for POSIX shells whatever the user's shell is.
    pub fn spawn_in(
        &self,
        directory: &str,
        environment: &[(String, String)],
        script: Option<&str>,
        pty: Option<Pty>,
    ) -> Process {
        let command = in_directory(directory, environment, script);
        self.spawn(Some(&command), pty)
    }

    /// Starts `command` through the host's shell, or the shell itself when
    /// there is none, and returns at once. With a `pty` the program runs on
    /// a pseudo-terminal, as in an interactive session. Failing to start is
    /// reported as an error message and an exit of `None` in the events.
    pub fn spawn(&self, command: Option<&str>, pty: Option<Pty>) -> Process {
        let (sender, events) = std::sync::mpsc::channel();
        let (input, inputs) = unbounded_channel();
        let (abandon, abandoned) = oneshot::channel();
        let session = self.clone();
        let command = command.map(str::to_owned);
        // Not cancelled by dropping: the task closes the channel itself when
        // it is told the events are gone, so the program on the host does not
        // sit blocked on a window nobody reads.
        drop(runtime::spawn(async move {
            let run = Run {
                command,
                pty,
                inputs,
                sender: &sender,
                abandoned,
            };
            if let Err(error) = run.drive(&session).await {
                let _ = sender.send(ExecEvent::Stderr(error.to_string().into_bytes()));
                let _ = sender.send(ExecEvent::Exit(None));
            }
        }));
        Process {
            events: ExecStream::from_task(events, abandon),
            input: ProcessInput { sender: input },
        }
    }
}

/// The command line that runs `script` in `directory` as `Session::spawn_in` describes.
fn in_directory(directory: &str, environment: &[(String, String)], script: Option<&str>) -> String {
    let valid = |name: &str| {
        name.chars()
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let mut steps = vec![format!("cd {}", quote(directory))];
    steps.extend(
        environment
            .iter()
            .filter(|(name, _)| valid(name))
            .map(|(name, value)| format!("export {name}={}", quote(value))),
    );
    steps.push(match script {
        Some(script) => script.to_owned(),
        // The shell replaces this one, so that ending it ends the program.
        None => "exec \"${SHELL:-sh}\" -l".to_owned(),
    });
    posix(&with_usual_places(&steps.join(" && ")))
}

/// One program being driven: its channel is read, written and closed here.
struct Run<'a> {
    command: Option<String>,
    pty: Option<Pty>,
    inputs: UnboundedReceiver<Input>,
    sender: &'a Sender<ExecEvent>,
    abandoned: oneshot::Receiver<()>,
}

impl Run<'_> {
    async fn drive(mut self, session: &Session) -> Result<(), RemoteError> {
        let mut channel = session.open_channel().await?;
        if let Some(pty) = &self.pty {
            channel
                .request_pty(
                    true,
                    &pty.term,
                    u32::from(pty.columns),
                    u32::from(pty.rows),
                    0,
                    0,
                    &[],
                )
                .await
                .map_err(ssh_error)?;
        }
        match self.command.take() {
            Some(command) => channel.exec(true, command).await,
            None => channel.request_shell(true).await,
        }
        .map_err(ssh_error)?;

        let mut status = None;
        let mut inputs_open = true;
        loop {
            let message = tokio::select! {
                message = channel.wait() => message,
                // The events were dropped (their sender is gone, which this
                // receiver reports as cancelled).
                _ = &mut self.abandoned => {
                    let _ = channel.close().await;
                    return Ok(());
                }
                input = self.inputs.recv(), if inputs_open => {
                    match input {
                        Some(Input::Data(bytes)) => {
                            channel.data_bytes(bytes).await.map_err(ssh_error)?;
                        }
                        Some(Input::Resize { columns, rows }) => {
                            channel
                                .window_change(u32::from(columns), u32::from(rows), 0, 0)
                                .await
                                .map_err(ssh_error)?;
                        }
                        // Ending the input, or letting go of it, is the end
                        // of what the program is sent.
                        Some(Input::Eof) | None => {
                            inputs_open = false;
                            channel.eof().await.map_err(ssh_error)?;
                        }
                    }
                    continue;
                }
            };
            let Some(message) = message else {
                break;
            };
            let event = match message {
                ChannelMsg::Data { data } => ExecEvent::Stdout(data.to_vec()),
                ChannelMsg::ExtendedData { data, ext: 1 } => ExecEvent::Stderr(data.to_vec()),
                ChannelMsg::ExitStatus { exit_status } => {
                    status = Some(exit_status);
                    continue;
                }
                ChannelMsg::Failure => return Err(ssh_error("the server refused the command")),
                _ => continue,
            };
            // Nobody is listening any more: close the channel.
            if self.sender.send(event).is_err() {
                let _ = channel.close().await;
                return Ok(());
            }
        }
        let _ = self.sender.send(ExecEvent::Exit(status));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_follows_a_change_of_folder_and_the_environment() {
        let line = in_directory(
            "/home/me/my proj",
            &[("A".to_owned(), "1 2".to_owned())],
            Some("make test"),
        );
        assert!(line.starts_with("sh -c '"), "{line}");
        assert!(
            line.contains(r"cd '\''/home/me/my proj'\'' && export A='\''1 2'\'' && make test"),
            "{line}"
        );
    }

    #[test]
    fn without_a_script_the_users_shell_takes_over_as_a_login_shell() {
        let line = in_directory("/home/me", &[], None);
        assert!(line.contains(r#"exec "${SHELL:-sh}" -l"#), "{line}");
    }
}
