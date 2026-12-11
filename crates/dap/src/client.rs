//! One connection to a debug adapter: requests answered by futures, events in a stream.
//!
//! Messages travel as `Content-Length` framed JSON, the way language servers' do, over the
//! adapter's standard input and output. A thread reads, a thread writes, and nothing here
//! needs an async runtime: a [`Call`] is a plain future any executor can drive, and dropping
//! one before it is answered tells the adapter, when it can listen, that the answer is no
//! longer wanted.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io::{BufReader, Read, Write};
use std::marker::PhantomData;
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak, mpsc};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::channel::{mpsc as events_channel, oneshot};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vireo_lsp::{Frame, encode_frame, read_frame};

use crate::DapError;
use crate::protocol::{
    Cancel, CancelArguments, Capabilities, Disconnect, DisconnectArguments, Event, OutputEvent,
    Request, Terminate,
};

/// How long an adapter gets to end after `disconnect` before it is killed.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// How long a program gets to end after `terminate`, before it is made to with `disconnect`.
const TERMINATE_GRACE: Duration = Duration::from_millis(1500);

/// How long an adapter that listens on a port gets to start listening.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How many lines of the adapter's error output are kept to explain a crash.
const STDERR_LINES: usize = 20;

/// Who wrote a line of the traffic log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The editor wrote it, to the adapter.
    Sent,
    /// The adapter wrote it, in a message.
    Received,
    /// The adapter wrote it to its error output.
    AdapterError,
}

/// Receives every message that crosses the connection, for the debug output channel. It runs
/// on the connection's threads, so it must not block.
pub type LogSink = Arc<LogFn>;

/// What a [`LogSink`] runs.
pub type LogFn = dyn Fn(Direction, &str) + Send + Sync;

/// The events of a connection, in the order the adapter sent them. The stream ends after
/// [`Event::AdapterExited`].
pub type Events = events_channel::UnboundedReceiver<Event>;

/// How the editor talks to an adapter it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// Over the adapter's standard input and output.
    Stdio,
    /// Over a local port the adapter is told to listen on, with `{port}` in its arguments. The
    /// program it starts shares its output streams, which is what the program prints.
    Tcp,
    /// Like [`Tcp`](Self::Tcp), for an adapter that reports the output of its program itself:
    /// what the process prints is its own, and for the log.
    Server,
}

/// How to start an adapter process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterCommand {
    /// The executable, as a path or a name looked up on `PATH`.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// The folder it runs in, which is ours when absent.
    pub cwd: Option<PathBuf>,
    /// Environment variables it gets besides ours.
    pub env: Vec<(String, String)>,
    /// How to reach it.
    pub connection: Connection,
}

/// The last lines an adapter printed, shared with the thread that reads them.
type Tail = Arc<Mutex<VecDeque<String>>>;

type Callback = Box<dyn FnOnce(Result<Value, DapError>) + Send>;

#[derive(Default)]
struct Pending {
    closed: bool,
    callbacks: HashMap<i64, (String, Callback)>,
}

struct Shared {
    out: mpsc::Sender<Vec<u8>>,
    pending: Mutex<Pending>,
    next_seq: AtomicI64,
    capabilities: Mutex<Capabilities>,
    /// Becomes ready when the adapter says `initialized`; taken by the one that waits for it.
    initialized: Mutex<Option<oneshot::Receiver<()>>>,
    log: Option<LogSink>,
    child: Mutex<Option<Child>>,
    /// The connection to a debug server that is not a process of this client, such as the one
    /// the Java language server starts, which has no end but the connection's.
    stream: Mutex<Option<TcpStream>>,
    /// How to open another connection to the same adapter, for the sessions it asks for.
    opener: Mutex<Option<Opener>>,
    /// Whether the adapter is a server that goes on listening when a session is over, so that it
    /// ends only when it is made to.
    serves: AtomicBool,
    /// Whether the session is of a program that was running before, which the adapter leaves
    /// running when it ends.
    attached: AtomicBool,
    /// Whether the events Vireo has no use for are passed on as [`Event::Custom`].
    custom_events: AtomicBool,
    /// Whether the adapter is being ended already.
    closing: AtomicBool,
    /// Whether the adapter runs on another computer, which Vireo did not start and which no one
    /// on this computer vouches for.
    elsewhere: bool,
}

/// The adapters that were started, for [`end_adapters`] to find the ones that still run.
static ADAPTERS: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// Opens one more connection to an adapter: to the one that runs, or to a new one. It is given
/// the log of the connection, which is the first one's when there is none.
pub type Opener = Arc<dyn Fn(Option<LogSink>) -> Result<(Client, Events), DapError> + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // The guarded data stays consistent when a callback panics, so a poisoned lock is usable.
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A connection to an adapter. Cheap to clone; all clones talk to the same adapter.
#[derive(Clone)]
pub struct Client {
    shared: Arc<Shared>,
}

impl Client {
    /// Starts the adapter and connects to it. Waits for the process, and for its port to
    /// open when it has one, so it belongs in the background.
    pub fn spawn(
        command: &AdapterCommand,
        log: Option<LogSink>,
    ) -> Result<(Self, Events), DapError> {
        let program = which::which(&command.program)
            .map_err(|_| DapError::NotFound(command.program.display().to_string()))?;
        let name = program
            .file_stem()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let port = match command.connection {
            Connection::Stdio => None,
            Connection::Tcp | Connection::Server => Some(free_port()?),
        };
        let mut child = start_process(&program, command, port)?;
        let tail = Arc::new(Mutex::new(VecDeque::new()));
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(DapError::Spawn(
                "the adapter has no standard streams".to_owned(),
            ));
        };
        let (sender, receiver) = events_channel::unbounded();
        let client = match port {
            None => {
                forward_output(&name, stderr, log.clone(), &tail, None)?;
                Self::connect_with(
                    &name,
                    stdout,
                    stdin,
                    log,
                    Some((child, tail)),
                    sender,
                    false,
                )?
            }
            Some(port) => {
                // The program may share the adapter's streams, and what they carry is then its
                // output.
                let shared = command.connection == Connection::Tcp;
                forward_output(
                    &name,
                    stdout,
                    log.clone(),
                    &tail,
                    shared.then_some(("stdout", &sender)),
                )?;
                forward_output(
                    &name,
                    stderr,
                    log.clone(),
                    &tail,
                    shared.then_some(("stderr", &sender)),
                )?;
                drop(stdin);
                let stream = connect_when_ready(port, &mut child).inspect_err(|_| {
                    let _ = vireo_platform::process::kill_tree(&mut child);
                })?;
                let writer = stream
                    .try_clone()
                    .map_err(|error| DapError::Spawn(error.to_string()))?;
                Self::connect_with(
                    &name,
                    stream,
                    writer,
                    log,
                    Some((child, tail)),
                    sender,
                    false,
                )?
            }
        };
        let log = client.shared.log.clone();
        client
            .shared
            .serves
            .store(command.connection == Connection::Server, Ordering::Relaxed);
        client.set_opener(if let Some(port) = port {
            // The sessions of an adapter that listens are connections to the same port.
            Arc::new(move |own: Option<LogSink>| {
                Self::connect_tcp("127.0.0.1", port, own.or_else(|| log.clone()))
            })
        } else {
            // One that speaks over its streams is started again for each.
            let command = command.clone();
            Arc::new(move |own: Option<LogSink>| Self::spawn(&command, own.or_else(|| log.clone())))
        });
        Ok((client, receiver))
    }

    /// Connects to a debug server that listens already, such as the one a Python program
    /// starts with `debugpy --listen`, which speaks the protocol itself. Waits for the
    /// connection, so it belongs in the background.
    pub fn connect_tcp(
        host: &str,
        port: u16,
        log: Option<LogSink>,
    ) -> Result<(Self, Events), DapError> {
        let stream = TcpStream::connect((host, port)).map_err(|error| {
            DapError::Spawn(format!("nothing listens on {host}:{port}: {error}"))
        })?;
        // Requests are small and waiting for more of them only slows stepping down.
        let _ = stream.set_nodelay(true);
        let (writer, kept) = (stream.try_clone(), stream.try_clone());
        let (Ok(writer), Ok(kept)) = (writer, kept) else {
            return Err(DapError::Spawn(
                "the connection cannot be shared".to_owned(),
            ));
        };
        let (events, receiver) = events_channel::unbounded();
        let name = format!("{host}-{port}");
        let elsewhere = !is_loopback(host);
        let client = Self::connect_with(&name, stream, writer, log, None, events, elsewhere)?;
        *lock(&client.shared.stream) = Some(kept);
        Ok((client, receiver))
    }

    /// Ends the connection to a debug server that has no process to end, which has nothing
    /// else to tell it that the session is over.
    fn shutdown_stream(&self) {
        if let Some(stream) = lock(&self.shared.stream).take() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// Connects over a pair of streams, such as the ends of an in-process adapter.
    pub fn connect<R, W>(
        name: &str,
        reader: R,
        writer: W,
        log: Option<LogSink>,
    ) -> Result<(Self, Events), DapError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (events, receiver) = events_channel::unbounded();
        let client = Self::connect_with(name, reader, writer, log, None, events, false)?;
        Ok((client, receiver))
    }

    fn connect_with<R, W>(
        name: &str,
        reader: R,
        writer: W,
        log: Option<LogSink>,
        process: Option<(Child, Tail)>,
        events: events_channel::UnboundedSender<Event>,
        elsewhere: bool,
    ) -> Result<Self, DapError>
    where
        R: Read + Send + 'static,
        W: Write + Send + 'static,
    {
        let (out, queue) = mpsc::channel();
        let (ready, initialized) = oneshot::channel();
        let (child, tail) = match process {
            Some((child, tail)) => (Some(child), Some(tail)),
            None => (None, None),
        };
        let client = Self {
            shared: Arc::new(Shared {
                out,
                pending: Mutex::new(Pending::default()),
                next_seq: AtomicI64::new(1),
                capabilities: Mutex::new(Capabilities::default()),
                initialized: Mutex::new(Some(initialized)),
                log,
                child: Mutex::new(child),
                stream: Mutex::new(None),
                opener: Mutex::new(None),
                serves: AtomicBool::new(false),
                attached: AtomicBool::new(false),
                custom_events: AtomicBool::new(false),
                closing: AtomicBool::new(false),
                elsewhere,
            }),
        };
        if lock(&client.shared.child).is_some() {
            let mut known = lock(&ADAPTERS);
            known.retain(|adapter| adapter.strong_count() > 0);
            known.push(Arc::downgrade(&client.shared));
        }
        spawn_thread(&format!("dap-{name}-writer"), move || {
            write_loop(writer, &queue);
        })?;
        let for_reader = client.clone();
        spawn_thread(&format!("dap-{name}-reader"), move || {
            for_reader.read_loop(reader, &events, ready, tail.as_ref());
        })?;
        Ok(client)
    }

    /// Sets how another connection to the adapter is made, for
    /// [`open_session`](Self::open_session).
    pub fn set_opener(&self, opener: Opener) {
        *lock(&self.shared.opener) = Some(opener);
    }

    /// Opens a connection for a session the adapter asked for with `startDebugging`: to the
    /// adapter that runs when it listens on a port, to one started again when it speaks over its
    /// streams. The traffic goes to `log`, or where the first connection's goes. Waits for the
    /// connection, so it belongs in the background.
    pub fn open_session(&self, log: Option<LogSink>) -> Result<(Self, Events), DapError> {
        let opener = lock(&self.shared.opener).clone();
        match opener {
            Some(open) => {
                let (client, events) = open(log)?;
                // A session may ask for sessions in turn: the program that a test runner
                // starts starts workers of its own, and each is another connection.
                client.set_opener(open);
                Ok((client, events))
            }
            None => Err(DapError::Spawn(
                "this adapter cannot take another session".to_owned(),
            )),
        }
    }

    /// Whether the adapter runs on another computer: a server that was reached by an address
    /// that is not this computer's. What it asks to have run here is not what the user chose.
    pub fn is_elsewhere(&self) -> bool {
        self.shared.elsewhere
    }

    /// What the adapter said it can do; nothing is known before `initialize` is answered.
    pub fn capabilities(&self) -> Capabilities {
        lock(&self.shared.capabilities).clone()
    }

    pub(crate) fn set_capabilities(&self, capabilities: Capabilities) {
        *lock(&self.shared.capabilities) = capabilities;
    }

    /// Resolves once the adapter says it is ready for breakpoints, or to `false` when the
    /// connection ends first. Only the first call can wait for it.
    pub fn initialized(&self) -> impl Future<Output = bool> + Send + use<> {
        let receiver = lock(&self.shared.initialized).take();
        async move {
            match receiver {
                Some(receiver) => receiver.await.is_ok(),
                None => true,
            }
        }
    }

    /// Sends a request. The answer arrives through the returned future, which asks the
    /// adapter to cancel the request when it is dropped before then.
    pub fn request<R: Request>(&self, arguments: &R::Arguments) -> Call<R::Body> {
        let (sender, receiver) = oneshot::channel();
        let arguments = serde_json::to_value(arguments).unwrap_or(Value::Null);
        let id = self.send_request(
            R::COMMAND,
            arguments,
            Box::new(move |result| {
                // The caller may have dropped the future; nothing to report then.
                let _ = sender.send(result);
            }),
        );
        Call {
            shared: Arc::clone(&self.shared),
            id,
            receiver,
            done: false,
            body: PhantomData,
        }
    }

    /// Sends a request whose answer is of no interest.
    pub fn notify<R: Request>(&self, arguments: &R::Arguments) {
        let arguments = serde_json::to_value(arguments).unwrap_or(Value::Null);
        self.send_request(R::COMMAND, arguments, Box::new(|_| {}));
    }

    /// Ends the session: the adapter is asked to disconnect, and killed if it has not ended a
    /// moment later. With `terminate`, the program ends too: it is asked to first, when the
    /// adapter can, so that it gets to clean up, and `disconnect` ends it if it does not.
    pub fn close(&self, terminate: bool) {
        // Once is enough: the one that began it goes on.
        if self.shared.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        let client = self.clone();
        let wait_for_terminate = terminate && self.capabilities().supports_terminate_request;
        let ending = std::thread::Builder::new()
            .name("dap-reaper".to_owned())
            .spawn(move || {
                if wait_for_terminate {
                    client.terminate_and_wait();
                }
                let answered = client.disconnect(terminate);
                client.shutdown_stream();
                if answered && client.shared.serves.load(Ordering::Relaxed) {
                    // A server does not end by itself: what the session asked of it is done.
                    std::thread::sleep(Duration::from_millis(100));
                    kill(&client.shared);
                    return;
                }
                let started = Instant::now();
                while started.elapsed() < SHUTDOWN_GRACE {
                    if exited(&client.shared) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                kill(&client.shared);
            });
        if let Err(error) = ending {
            tracing::warn!(%error, "cannot watch the adapter end");
            self.notify::<Disconnect>(&DisconnectArguments {
                terminate_debuggee: terminate,
            });
            kill(&self.shared);
        }
    }

    /// Whether the adapter process runs; a connection that has no process of its own never
    /// does.
    pub fn is_running(&self) -> bool {
        !exited(&self.shared)
    }

    /// Passes the events of the adapter that Vireo has no use for itself on as
    /// [`Event::Custom`], which are dropped otherwise.
    pub fn forward_custom_events(&self, forward: bool) {
        self.shared.custom_events.store(forward, Ordering::Relaxed);
    }

    /// Sends a request that is none of those of the protocol that Vireo knows, as the adapter
    /// names it. The answer is the body of the response.
    pub fn custom_request(&self, command: &str, arguments: Value) -> Call<Value> {
        let (sender, receiver) = oneshot::channel();
        let id = self.send_request(
            command,
            arguments,
            Box::new(move |result| {
                // The caller may have dropped the future; nothing to report then.
                let _ = sender.send(result);
            }),
        );
        Call {
            shared: Arc::clone(&self.shared),
            id,
            receiver,
            done: false,
            body: PhantomData,
        }
    }

    /// Says that the session is one of a program that was running before: ending the session
    /// leaves the program running, and so does the end of the application.
    pub fn set_attached(&self, attached: bool) {
        self.shared.attached.store(attached, Ordering::Relaxed);
    }

    /// Asks the adapter to disconnect, and waits until it answers or [`SHUTDOWN_GRACE`] is over;
    /// whether it answered.
    fn disconnect(&self, terminate: bool) -> bool {
        let (answered, answer) = mpsc::channel();
        let arguments = serde_json::to_value(DisconnectArguments {
            terminate_debuggee: terminate,
        })
        .unwrap_or(Value::Null);
        self.send_request(
            Disconnect::COMMAND,
            arguments,
            Box::new(move |_| {
                let _ = answered.send(());
            }),
        );
        answer.recv_timeout(SHUTDOWN_GRACE).is_ok()
    }

    /// Asks the program to end, and waits until the adapter answers or [`TERMINATE_GRACE`] is
    /// over.
    fn terminate_and_wait(&self) {
        let (answered, answer) = mpsc::channel();
        self.send_request(
            Terminate::COMMAND,
            Value::Null,
            Box::new(move |_| {
                let _ = answered.send(());
            }),
        );
        let _ = answer.recv_timeout(TERMINATE_GRACE);
    }

    /// Ends the adapter process now.
    pub fn kill(&self) {
        kill(&self.shared);
    }

    fn send_request(&self, command: &str, arguments: Value, callback: Callback) -> i64 {
        let seq = self.shared.next_seq.fetch_add(1, Ordering::Relaxed);
        {
            let mut pending = lock(&self.shared.pending);
            if pending.closed {
                drop(pending);
                callback(Err(DapError::AdapterExited));
                return seq;
            }
            pending
                .callbacks
                .insert(seq, (command.to_owned(), callback));
        }
        let mut message = json!({"seq": seq, "type": "request", "command": command});
        if !arguments.is_null() {
            message["arguments"] = arguments;
        }
        if !self.send(&message) {
            let callback = lock(&self.shared.pending).callbacks.remove(&seq);
            if let Some((_, callback)) = callback {
                callback(Err(DapError::AdapterExited));
            }
        }
        seq
    }

    fn send(&self, message: &Value) -> bool {
        send(&self.shared, message)
    }

    fn fail_all(&self) {
        let callbacks = {
            let mut pending = lock(&self.shared.pending);
            pending.closed = true;
            std::mem::take(&mut pending.callbacks)
        };
        for (_, callback) in callbacks.into_values() {
            callback(Err(DapError::AdapterExited));
        }
    }

    fn read_loop<R: Read>(
        &self,
        reader: R,
        events: &events_channel::UnboundedSender<Event>,
        ready: oneshot::Sender<()>,
        tail: Option<&Tail>,
    ) {
        let mut ready = Some(ready);
        let mut reader = BufReader::new(reader);
        loop {
            match read_frame(&mut reader) {
                Ok(Frame::Message(body)) => {
                    let text = String::from_utf8_lossy(&body);
                    self.log(Direction::Received, &text);
                    match serde_json::from_slice::<Value>(&body) {
                        Ok(message) => self.dispatch(message, events, &mut ready),
                        Err(error) => tracing::warn!(%error, "dropping a malformed dap message"),
                    }
                }
                Ok(Frame::Malformed(reason)) => {
                    tracing::warn!(%reason, "dropping a malformed dap frame");
                }
                Ok(Frame::Eof) => break,
                Err(error) => {
                    tracing::debug!(%error, "the dap stream failed");
                    break;
                }
            }
        }
        self.fail_all();
        let status = wait_for_exit(&self.shared);
        let stderr = tail.and_then(|tail| {
            let lines = lock(tail);
            (!lines.is_empty()).then(|| {
                lines
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
        });
        // The receiver may be gone already, when the session was dropped.
        let _ = events.unbounded_send(Event::AdapterExited { status, stderr });
    }

    fn dispatch(
        &self,
        mut message: Value,
        events: &events_channel::UnboundedSender<Event>,
        ready: &mut Option<oneshot::Sender<()>>,
    ) {
        match message.get("type").and_then(Value::as_str) {
            Some("response") => self.resolve(&mut message),
            Some("event") => {
                let name = message
                    .get("event")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let body = message.get_mut("body").map_or(Value::Null, Value::take);
                let event = match Event::parse(&name, body.clone()) {
                    Some(event) => event,
                    None if self.shared.custom_events.load(Ordering::Relaxed) => {
                        Event::Custom { name, body }
                    }
                    None => return,
                };
                if let Event::Capabilities(update) = &event {
                    let mut known = lock(&self.shared.capabilities);
                    *known = known.updated(update);
                }
                if event == Event::Initialized
                    && let Some(ready) = ready.take()
                {
                    let _ = ready.send(());
                }
                let _ = events.unbounded_send(event);
            }
            Some("request") => self.reverse(&message, events),
            other => tracing::warn!(kind = ?other, "a dap message of an unknown type"),
        }
    }

    fn resolve(&self, message: &mut Value) {
        let Some(seq) = message.get("request_seq").and_then(Value::as_i64) else {
            tracing::warn!("a dap response without request_seq");
            return;
        };
        let Some((command, callback)) = lock(&self.shared.pending).callbacks.remove(&seq) else {
            // A request that was cancelled, or an answer that came twice.
            return;
        };
        let success = message
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let result = if success {
            Ok(message.get_mut("body").map_or(Value::Null, Value::take))
        } else {
            Err(failure(&command, message))
        };
        callback(result);
    }

    /// Handles a request of the adapter: the ones Vireo supports become events, which the
    /// editor answers through the [`Reverse`] they carry, and the others are refused.
    fn reverse(&self, request: &Value, events: &events_channel::UnboundedSender<Event>) {
        let command = request
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let arguments = request.get("arguments").cloned().unwrap_or(Value::Null);
        let responder = Responder(Arc::new(Answer {
            shared: Arc::clone(&self.shared),
            seq: request.get("seq").cloned().unwrap_or(Value::Null),
            command: command.to_owned(),
            answered: AtomicBool::new(false),
        }));
        let event = match command {
            "startDebugging" => parse_arguments(arguments)
                .map(|arguments| Event::StartDebugging(Reverse::new(arguments, responder.clone()))),
            "runInTerminal" => parse_arguments(arguments)
                .map(|arguments| Event::RunInTerminal(Reverse::new(arguments, responder.clone()))),
            _ => Err(format!("{command} is not supported by this editor")),
        };
        match event {
            Ok(event) => {
                // A session that is gone drops the event, and with it the request, which is
                // refused then.
                let _ = events.unbounded_send(event);
            }
            Err(message) => responder.fail(&message),
        }
    }

    fn log(&self, direction: Direction, text: &str) {
        log(&self.shared, direction, text);
    }
}

fn log(shared: &Shared, direction: Direction, text: &str) {
    if let Some(sink) = &shared.log {
        sink(direction, text);
    }
}

fn send(shared: &Shared, message: &Value) -> bool {
    let frame = encode_frame(message);
    log(shared, Direction::Sent, &message.to_string());
    shared.out.send(frame).is_ok()
}

/// The error an unsuccessful answer stands for.
fn failure(command: &str, message: &Value) -> DapError {
    let text = message
        .get("body")
        .and_then(|body| body.get("error"))
        .and_then(|error| error.get("format"))
        .or_else(|| message.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("the request failed");
    if text == "cancelled" {
        return DapError::Cancelled;
    }
    DapError::Response {
        command: command.to_owned(),
        message: text.to_owned(),
    }
}

/// Whether the adapter has ended; true for a connection that has no process.
fn exited(shared: &Shared) -> bool {
    match lock(&shared.child).as_mut() {
        Some(child) => matches!(child.try_wait(), Ok(Some(_)) | Err(_)),
        None => true,
    }
}

/// Ends the adapters that still run, and waits for them for at most `limit`: the ones that were
/// being ended go on with it, which the end of the process would cut short, and the ones that
/// were not, such as those of a session the application ended with, are ended as a session ends.
/// What is left after `limit` is killed.
pub fn end_adapters(limit: Duration) {
    let running: Vec<Client> = lock(&ADAPTERS)
        .iter()
        .filter_map(Weak::upgrade)
        .map(|shared| Client { shared })
        .filter(|client| !exited(&client.shared))
        .collect();
    tracing::debug!(count = running.len(), "ending the debug adapters that run");
    for client in &running {
        client.close(!client.shared.attached.load(Ordering::Relaxed));
    }
    let started = Instant::now();
    while started.elapsed() < limit && !running.iter().all(|client| exited(&client.shared)) {
        std::thread::sleep(Duration::from_millis(25));
    }
    for client in &running {
        kill(&client.shared);
    }
}

fn kill(shared: &Shared) {
    if let Some(child) = lock(&shared.child).as_mut()
        && let Err(error) = vireo_platform::process::kill_tree(child)
    {
        tracing::debug!(%error, "the adapter was gone before it was killed");
    }
}

/// Waits for the adapter to end after its streams closed, and kills it when it does not.
fn wait_for_exit(shared: &Shared) -> Option<i32> {
    let started = Instant::now();
    loop {
        {
            let mut child = lock(&shared.child);
            let child = child.as_mut()?;
            match child.try_wait() {
                Ok(Some(status)) => return status.code(),
                Err(_) => return None,
                Ok(None) if started.elapsed() > SHUTDOWN_GRACE => {
                    let _ = vireo_platform::process::kill_tree(child);
                    return child.wait().ok().and_then(|status| status.code());
                }
                Ok(None) => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn write_loop<W: Write>(mut writer: W, queue: &mpsc::Receiver<Vec<u8>>) {
    for frame in queue {
        if let Err(error) = writer.write_all(&frame).and_then(|()| writer.flush()) {
            tracing::debug!(%error, "a dap write failed");
            return;
        }
    }
}

/// Where program output goes, and as which kind: the events of the connection.
type Program<'a> = Option<(&'static str, &'a events_channel::UnboundedSender<Event>)>;

/// Reads `stream` as the adapter writes it: the traffic log gets each line, the tail keeps
/// the last ones, and `program` gets the text as it comes, even the part of a line a prompt
/// has written.
fn read_output<R: Read>(
    mut stream: R,
    log: Option<&LogFn>,
    tail: &Mutex<VecDeque<String>>,
    program: Option<&(&'static str, events_channel::UnboundedSender<Event>)>,
) {
    let mut pending = String::new();
    let mut first = true;
    let mut chunk = [0_u8; 4096];
    // A character may be cut in two by the end of a chunk.
    let mut cut = Vec::new();
    while let Ok(count) = stream.read(&mut chunk) {
        if count == 0 {
            break;
        }
        cut.extend_from_slice(&chunk[..count]);
        let valid = match std::str::from_utf8(&cut) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Ok(_) | Err(_) => cut.len(),
        };
        let text = String::from_utf8_lossy(&cut[..valid]).into_owned();
        cut.drain(..valid);
        if let Some((category, events)) = program {
            let shown = if std::mem::take(&mut first) {
                without_banner(&text)
            } else {
                &text
            };
            let _ = events.unbounded_send(Event::Output(OutputEvent {
                category: Some((*category).to_owned()),
                output: shown.to_owned(),
                source: None,
                line: None,
            }));
        }
        pending.push_str(&text);
        while let Some(end) = pending.find('\n') {
            let line: String = pending.drain(..=end).collect();
            note_line(line.trim_end_matches(['\r', '\n']), log, tail);
        }
    }
    if !pending.is_empty() {
        note_line(&pending, log, tail);
    }
}

/// What an adapter that shares its streams with the program says first, about itself: Delve
/// tells where it listens. It is not what the program prints.
const ADAPTER_BANNER: &str = "DAP server listening at:";

/// `text`, the first thing an adapter wrote, without the line it announces itself with.
fn without_banner(text: &str) -> &str {
    match text.strip_prefix(ADAPTER_BANNER) {
        Some(rest) => rest.split_once('\n').map_or("", |(_, after)| after),
        None => text,
    }
}

fn note_line(line: &str, log: Option<&LogFn>, tail: &Mutex<VecDeque<String>>) {
    if let Some(log) = log {
        log(Direction::AdapterError, line);
    }
    let mut lines = lock(tail);
    if lines.len() == STDERR_LINES {
        lines.pop_front();
    }
    lines.push_back(line.to_owned());
}

/// Logs what the adapter prints on `stream`, and keeps its last lines in `tail`. Output of
/// `program` goes to its events as well.
fn forward_output<R: Read + Send + 'static>(
    name: &str,
    stream: R,
    log: Option<LogSink>,
    tail: &Tail,
    program: Program<'_>,
) -> Result<(), DapError> {
    let tail = Arc::clone(tail);
    let program = program.map(|(category, events)| (category, events.clone()));
    spawn_thread(&format!("dap-{name}-output"), move || {
        read_output(stream, log.as_deref(), &tail, program.as_ref());
    })
}

fn start_process(
    program: &Path,
    command: &AdapterCommand,
    port: Option<u16>,
) -> Result<Child, DapError> {
    let mut process = Command::new(program);
    let port = port.map(|port| port.to_string());
    process
        .args(command.args.iter().map(|arg| match &port {
            Some(port) => arg.replace("{port}", port),
            None => arg.clone(),
        }))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &command.cwd {
        process.current_dir(cwd);
    }
    process.envs(command.env.iter().map(|(name, value)| (name, value)));
    vireo_platform::process::background(&mut process);
    process
        .spawn()
        .map_err(|error| DapError::Spawn(error.to_string()))
}

/// A port nothing listens on, for an adapter that is told where to listen.
pub(crate) fn free_port() -> Result<u16, DapError> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .and_then(|listener| listener.local_addr())
        .map(|address| address.port())
        .map_err(|error| DapError::Spawn(error.to_string()))
}

/// Whether `host` is this computer.
fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// Connects to the adapter on `port` once it listens, which takes it a moment to start doing.
fn connect_when_ready(port: u16, child: &mut Child) -> Result<TcpStream, DapError> {
    let started = Instant::now();
    loop {
        match TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
            Ok(stream) => {
                // Requests are small and waiting for more of them only slows stepping down.
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) if started.elapsed() > CONNECT_TIMEOUT => {
                return Err(DapError::Spawn(format!(
                    "the adapter did not listen on port {port}: {error}"
                )));
            }
            Err(_) => {}
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(DapError::Spawn(format!(
                "the adapter ended at once ({status})"
            )));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn spawn_thread(name: &str, run: impl FnOnce() + Send + 'static) -> Result<(), DapError> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(run)
        .map(drop)
        .map_err(|error| DapError::Spawn(error.to_string()))
}

/// The answer to a request, as a future. Dropping it before it is ready withdraws the request.
#[must_use = "a request is only useful when its answer is read"]
pub struct Call<B> {
    shared: Arc<Shared>,
    id: i64,
    receiver: oneshot::Receiver<Result<Value, DapError>>,
    done: bool,
    body: PhantomData<fn() -> B>,
}

impl<B: DeserializeOwned> Future for Call<B> {
    type Output = Result<B, DapError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let outcome = match Pin::new(&mut self.receiver).poll(cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Ok(outcome)) => outcome,
            Poll::Ready(Err(_)) => Err(DapError::AdapterExited),
        };
        self.done = true;
        Poll::Ready(outcome.and_then(|body| {
            serde_json::from_value(body).map_err(|error| DapError::Protocol(error.to_string()))
        }))
    }
}

impl<B> Drop for Call<B> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let withdrawn = lock(&self.shared.pending)
            .callbacks
            .remove(&self.id)
            .is_some();
        if !withdrawn || !lock(&self.shared.capabilities).supports_cancel_request {
            return;
        }
        let client = Client {
            shared: Arc::clone(&self.shared),
        };
        client.notify::<Cancel>(&CancelArguments {
            request_id: self.id,
        });
    }
}

/// The arguments of a request of the adapter, or why they cannot be read.
fn parse_arguments<A: DeserializeOwned>(arguments: Value) -> Result<A, String> {
    serde_json::from_value(arguments).map_err(|error| format!("malformed arguments: {error}"))
}

/// What answers one request of the adapter.
struct Answer {
    shared: Arc<Shared>,
    /// The `seq` of the request, which the answer names.
    seq: Value,
    command: String,
    answered: AtomicBool,
}

impl Answer {
    fn send(&self, success: bool, body: Value, message: Option<&str>) {
        if self.answered.swap(true, Ordering::AcqRel) {
            return;
        }
        let seq = self.shared.next_seq.fetch_add(1, Ordering::Relaxed);
        let mut response = json!({
            "seq": seq,
            "type": "response",
            "request_seq": self.seq,
            "success": success,
            "command": self.command,
        });
        if success {
            response["body"] = body;
        }
        if let Some(message) = message {
            response["message"] = json!(message);
        }
        send(&self.shared, &response);
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        // An adapter waits for its answer for ever, which no dropped event may leave undone.
        self.send(false, Value::Null, Some("the editor did not answer"));
    }
}

/// Answers a request of the adapter. The first answer is sent and the others are ignored; a
/// request that is dropped unanswered is refused.
#[derive(Clone)]
struct Responder(Arc<Answer>);

impl Responder {
    fn fail(&self, message: &str) {
        self.0.send(false, Value::Null, Some(message));
    }
}

/// A request the adapter makes of the editor, with what it asks and how to answer it.
#[derive(Clone)]
pub struct Reverse<A> {
    /// What the adapter asks.
    pub arguments: A,
    responder: Responder,
}

impl<A> Reverse<A> {
    fn new(arguments: A, responder: Responder) -> Self {
        Self {
            arguments,
            responder,
        }
    }

    /// Tells the adapter it is done, with `body` for what the request answers with.
    pub fn succeed(&self, body: Value) {
        self.responder.0.send(true, body, None);
    }

    /// Tells the adapter it is not, and why.
    pub fn fail(&self, message: &str) {
        self.responder.fail(message);
    }
}

impl<A: std::fmt::Debug> std::fmt::Debug for Reverse<A> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Reverse")
            .field("command", &self.responder.0.command)
            .field("arguments", &self.arguments)
            .finish_non_exhaustive()
    }
}

impl<A: PartialEq> PartialEq for Reverse<A> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.responder.0, &other.responder.0) && self.arguments == other.arguments
    }
}

#[cfg(test)]
mod tests {
    use futures::StreamExt as _;
    use futures::executor::block_on;

    use super::*;

    /// A stream that gives out its pieces one at a time, as a pipe does.
    struct Pieces(VecDeque<&'static [u8]>);

    impl Read for Pieces {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let Some(piece) = self.0.pop_front() else {
                return Ok(0);
            };
            buffer[..piece.len()].copy_from_slice(piece);
            Ok(piece.len())
        }
    }

    #[test]
    fn what_a_program_writes_to_the_streams_of_its_adapter_becomes_output() {
        let (events, mut received) = events_channel::unbounded();
        let tail = Mutex::new(VecDeque::new());
        // A prompt with no line break, and a character cut in two.
        let pieces = Pieces(VecDeque::from([
            b"Name: ".as_slice(),
            b"caf\xc3".as_slice(),
            b"\xa9\nbye\n".as_slice(),
        ]));

        read_output(pieces, None, &tail, Some(&("stdout", events.clone())));
        drop(events);

        let mut text = String::new();
        while let Some(Event::Output(output)) = block_on(received.next()) {
            assert_eq!(output.category.as_deref(), Some("stdout"));
            text.push_str(&output.output);
        }
        assert_eq!(text, "Name: caf\u{e9}\nbye\n");
        let lines: Vec<String> = lock(&tail).iter().cloned().collect();
        assert_eq!(lines, ["Name: caf\u{e9}", "bye"]);
    }

    #[test]
    fn only_this_computers_own_addresses_are_loopback() {
        for host in ["localhost", "LocalHost", "127.0.0.1", "::1", "[::1]"] {
            assert!(is_loopback(host), "{host}");
        }
        for host in [
            "10.0.0.5",
            "example.org",
            "0.0.0.0",
            "127.0.0.1.example.org",
        ] {
            assert!(!is_loopback(host), "{host}");
        }
    }

    #[test]
    fn an_adapter_reached_by_a_loopback_address_is_not_elsewhere() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let (client, _events) = Client::connect_tcp("127.0.0.1", port, None).expect("a connection");
        assert!(!client.is_elsewhere());
    }

    #[test]
    fn the_line_an_adapter_announces_itself_with_is_not_the_programs_output() {
        assert_eq!(
            without_banner("DAP server listening at: 127.0.0.1:5000\nstarting\n"),
            "starting\n"
        );
        assert_eq!(without_banner("DAP server listening at: [::]:1\n"), "");
        assert_eq!(without_banner("starting\n"), "starting\n");
    }
}
