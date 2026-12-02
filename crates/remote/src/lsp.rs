//! Language servers that run on the host.
//!
//! [`RemoteLauncher`] starts a server in an exec channel of the SSH
//! connection and gives the client its standard streams, so the client that
//! talks to a server on this machine talks to this one too. The paths the
//! two sides use differ, which [`UriMap`] translates in every message.

use std::collections::HashMap;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use vireo_lsp::{Launched, Launcher, LspError, ServerConfig, ServerProcess, UriMap};

use crate::error::RemoteError;
use crate::exec::{ExecEvent, ExecStream, Wait};
use crate::paths;
use crate::process::{Process, ProcessInput};
use crate::session::Session;
use crate::shell::{posix, quote, with_usual_places};

/// How often a stream notices that the server was told to end.
const POLL: Duration = Duration::from_millis(100);

impl Session {
    /// Where each of `programs` is on the host: the names found, mapped to
    /// the path of the executable. Names that are not installed are left
    /// out.
    pub fn find_programs(
        &self,
        programs: &[&str],
    ) -> impl Future<Output = Result<HashMap<String, String>, RemoteError>> + Send + 'static + use<>
    {
        let names: Vec<String> = programs.iter().map(|name| quote(name)).collect();
        let script = with_usual_places(&format!(
            "for name in {}; do path=$(command -v \"$name\") && printf '%s\\t%s\\n' \"$name\" \"$path\"; done",
            names.join(" ")
        ));
        let running = self.exec(&posix(&script));
        async move {
            let output = running.await?;
            let text = String::from_utf8_lossy(&output.stdout);
            Ok(text
                .lines()
                .filter_map(|line| line.split_once('\t'))
                // `command -v` names builtins and aliases by themselves.
                .filter(|(_, path)| path.starts_with('/'))
                .map(|(name, path)| (name.to_owned(), path.to_owned()))
                .collect())
        }
    }
}

/// Starts language servers on the host of a session.
#[derive(Debug, Clone)]
pub struct RemoteLauncher {
    session: Session,
}

impl RemoteLauncher {
    /// A launcher for servers on the host `session` is connected to.
    pub fn new(session: Session) -> Self {
        Self { session }
    }

    /// The command line that starts `config` in `directory`, a POSIX path of
    /// the host, with the variables of `env` set.
    fn command_line(config: &ServerConfig, directory: &str, env: &[(String, String)]) -> String {
        let mut words = Vec::new();
        if !env.is_empty() {
            words.push("env".to_owned());
            words.extend(
                env.iter()
                    .map(|(name, value)| format!("{name}={}", quote(value))),
            );
        }
        words.push(quote(&config.command.to_string_lossy()));
        words.extend(config.args.iter().map(|arg| quote(arg)));
        posix(&with_usual_places(&format!(
            "cd {} && exec {}",
            quote(directory),
            words.join(" ")
        )))
    }
}

impl Launcher for RemoteLauncher {
    fn launch(
        &self,
        config: &ServerConfig,
        root: &Path,
        env: &[(String, String)],
    ) -> Result<Launched, LspError> {
        let host_root = paths::root_for(&self.session.host().alias);
        let directory = paths::to_remote(&host_root, root)
            .ok_or_else(|| LspError::InvalidPath(root.display().to_string()))?;
        let process = self
            .session
            .spawn(Some(&Self::command_line(config, &directory, env)), None);
        let (stdout, stderr, server) = split(process);
        Ok(Launched {
            reader: Box::new(stdout),
            writer: Box::new(server.input.clone()),
            stderr: Box::new(stderr),
            process: Box::new(server),
            // The whole host is mapped, not just the folder: definitions lead
            // into libraries and toolchains that lie anywhere.
            uri_map: Some(UriMap::new(&host_root, "/")?),
            local: false,
        })
    }
}

/// The standard output and error of a program as the streams a client
/// reads, and the program itself.
fn split(process: Process) -> (Pipe, Pipe, Remote) {
    let Process { events, input } = process;
    let (out_sender, out) = pipe();
    let (err_sender, err) = pipe();
    let ended = Arc::new(Ended::default());
    let remote = Remote {
        input,
        ended: Arc::clone(&ended),
    };
    let pump = std::thread::Builder::new()
        .name("vireo-ssh-server".to_owned())
        .spawn(move || pump(&events, &out_sender, &err_sender, &ended));
    if let Err(error) = pump {
        tracing::warn!(%error, "cannot read the output of a program on the host");
        remote.ended.finish(None);
    }
    (out, err, remote)
}

/// Passes on what a program prints until it ends or is told to end.
fn pump(events: &ExecStream, out: &Sender<Vec<u8>>, err: &Sender<Vec<u8>>, ended: &Ended) {
    let mut status = None;
    while !ended.killed.load(Ordering::Acquire) {
        match events.next(POLL) {
            Ok(ExecEvent::Stdout(bytes)) => {
                let _ = out.send(bytes);
            }
            Ok(ExecEvent::Stderr(bytes)) => {
                let _ = err.send(bytes);
            }
            Ok(ExecEvent::Exit(code)) => {
                status = code.and_then(|code| i32::try_from(code).ok());
            }
            Err(Wait::Quiet) => {}
            Err(Wait::Finished) => break,
        }
    }
    // The streams end with the program, whichever way it did.
    ended.finish(status);
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether, and how, a program ended.
#[derive(Default)]
struct Ended {
    status: Mutex<Status>,
    changed: Condvar,
    /// The client is done with the program: its channel is let go of.
    killed: AtomicBool,
}

/// How far a program is.
#[derive(Clone, Copy, Default)]
enum Status {
    #[default]
    Running,
    /// Ended, with its exit code when it had one.
    Ended(Option<i32>),
}

impl Ended {
    fn finish(&self, status: Option<i32>) {
        *lock(&self.status) = Status::Ended(status);
        self.changed.notify_all();
    }
}

/// A program on the host, as the client sees a server process.
struct Remote {
    input: ProcessInput,
    ended: Arc<Ended>,
}

impl ServerProcess for Remote {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        match *lock(&self.ended.status) {
            Status::Running => None,
            Status::Ended(code) => Some(code),
        }
    }

    fn kill(&mut self) {
        self.ended.killed.store(true, Ordering::Release);
        // A server that reads its input to the end stops at once.
        self.input.close();
    }

    fn wait(&mut self) -> Option<i32> {
        let mut status = lock(&self.ended.status);
        loop {
            if let Status::Ended(code) = *status {
                return code;
            }
            status = self
                .ended
                .changed
                .wait(status)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

fn pipe() -> (Sender<Vec<u8>>, Pipe) {
    let (sender, receiver) = channel();
    (
        sender,
        Pipe {
            receiver,
            pending: Vec::new(),
            read: 0,
        },
    )
}

/// What a program printed, read like the output of a local process: it
/// blocks until there is something, and ends when the program does.
struct Pipe {
    receiver: Receiver<Vec<u8>>,
    pending: Vec<u8>,
    read: usize,
}

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.read == self.pending.len() {
            match self.receiver.recv() {
                Ok(bytes) => {
                    self.pending = bytes;
                    self.read = 0;
                }
                Err(_) => return Ok(0),
            }
        }
        let rest = &self.pending[self.read..];
        let len = rest.len().min(buf.len());
        buf[..len].copy_from_slice(&rest[..len]);
        self.read += len;
        Ok(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_starts_in_its_folder_through_the_shell_with_the_usual_places_on_the_path() {
        let config = ServerConfig {
            name: "ra".to_owned(),
            command: "/home/me/.cargo/bin/rust-analyzer".into(),
            args: vec!["--flag".to_owned(), "two words".to_owned()],
            language_ids: Vec::new(),
        };
        let line = RemoteLauncher::command_line(&config, "/home/me/my proj", &[]);
        assert!(line.starts_with("sh -c '"), "{line}");
        assert!(line.contains("$HOME/.cargo/bin"), "{line}");
        assert!(
            line.contains("cd '\\''/home/me/my proj'\\'' && exec /home/me/.cargo/bin/rust-analyzer --flag '\\''two words'\\''"),
            "{line}"
        );
    }

    #[test]
    fn the_environment_of_a_server_is_set_with_env_before_it_runs() {
        let config = ServerConfig {
            name: "ra".to_owned(),
            command: "/home/me/.cargo/bin/rust-analyzer".into(),
            args: Vec::new(),
            language_ids: Vec::new(),
        };
        let env = [
            ("RUSTUP_TOOLCHAIN".to_owned(), "stable".to_owned()),
            ("NOTE".to_owned(), "two words".to_owned()),
        ];
        let line = RemoteLauncher::command_line(&config, "/work", &env);
        assert!(
            line.contains(
                "&& exec env RUSTUP_TOOLCHAIN=stable NOTE='\\''two words'\\'' /home/me/.cargo/bin/rust-analyzer"
            ),
            "{line}"
        );
    }

    #[test]
    fn a_pipe_reads_what_arrives_in_pieces_and_ends_with_its_sender() {
        let (sender, mut pipe) = pipe();
        sender.send(b"hello ".to_vec()).unwrap();
        sender.send(b"world".to_vec()).unwrap();
        drop(sender);
        let mut text = String::new();
        let mut small = [0u8; 4];
        loop {
            let read = pipe.read(&mut small).unwrap();
            if read == 0 {
                break;
            }
            text.push_str(std::str::from_utf8(&small[..read]).unwrap());
        }
        assert_eq!(text, "hello world");
    }
}
