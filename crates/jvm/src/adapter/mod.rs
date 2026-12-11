//! The debug adapter: speaks the Debug Adapter Protocol to the editor, and the Java Debug
//! Wire Protocol to the virtual machine, which it starts or attaches to.
//!
//! One thread does the adapter's work: requests of the editor, events of the machine and
//! what the program prints all arrive as [`Msg`]s on one channel, and each is dealt with in
//! turn, so the state needs no locks. The machine is stopped as a whole whenever a thread of
//! it stops, which is what most Java debuggers do.

mod breakpoints;
mod coroutine;
mod entry;
mod hot;
mod inspect;
mod launch;
mod run;
mod stack;
mod target;
mod vm;

use std::io::{BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::dap::{self, Output};
use crate::jdwp::{Connection, Incoming, ObjectId};
use crate::sources::Sources;
use breakpoints::Breakpoints;
use inspect::Inspector;
use launch::{Process, Settings};
use stack::Handles;
use vm::Vm;

/// What the adapter's thread is told.
pub enum Msg {
    /// The editor sent a message.
    Dap(Value),
    /// The editor went away.
    DapClosed,
    /// The machine said something, or ended.
    Jdwp(Incoming),
    /// The program printed text, to `stdout` or `stderr`.
    Output(&'static str, String),
    /// One of the streams of the program ended.
    PumpDone,
}

/// How long the program gets to finish printing after the machine ended.
const DRAIN: Duration = Duration::from_secs(3);

/// How the editor and the machine are being served.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the state of a session, flag by flag"
)]
pub(crate) struct Adapter {
    out: Arc<Output>,
    tx: Sender<Msg>,
    /// Whether the editor can run a program in a terminal for the adapter.
    terminal: bool,
    settings: Option<Settings>,
    process: Option<Process>,
    /// The file with the class path of the program, which is removed with the session.
    argfile: Option<tempfile::TempPath>,
    vm: Option<Vm>,
    sources: Sources,
    breakpoints: Breakpoints,
    handles: Handles,
    /// What the program stopped on, until it goes on.
    stopped: Option<run::Stop>,
    /// How many times the machine was stopped as a whole, which is how many times it has to
    /// be let go.
    suspensions: u32,
    /// The machine waits at its start for the editor to say it is ready.
    waiting_at_start: bool,
    /// Whether the editor has said it is ready.
    configured: bool,
    /// The streams of the program that are still read.
    pumps: usize,
    /// When the machine ended: the program may have more to print.
    closing: Option<Instant>,
    finished: bool,
    /// Whether the machine was started by the adapter, which ends it with the session.
    launched: bool,
    exception_filters: Vec<String>,
    exception_request: Option<i32>,
    step_request: Option<i32>,
    /// The step over that follows a coroutine, when one does.
    watch: Option<coroutine::Watch>,
    /// Where the program waits for before it runs, when it was asked to stop at its start.
    entry: Option<entry::Entry>,
    /// What watches the classes of the program for code changes.
    hot: Option<hot::Hot>,
}

/// Serves one session on `input` and `output`; the code the process exits with.
pub fn serve(input: impl Read + Send + 'static, output: impl Write + Send + 'static) -> i32 {
    let (tx, rx) = mpsc::channel();
    let reader_tx = tx.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(input);
        while let Ok(Some(message)) = dap::read_message(&mut reader) {
            if reader_tx.send(Msg::Dap(message)).is_err() {
                return;
            }
        }
        let _ = reader_tx.send(Msg::DapClosed);
    });
    let mut adapter = Adapter::new(Arc::new(Output::new(Box::new(output))), tx);
    adapter.run(&rx);
    0
}

/// Serves the editor on the standard streams of this process.
pub fn serve_stdio() -> i32 {
    serve(std::io::stdin(), std::io::stdout())
}

impl Adapter {
    fn new(out: Arc<Output>, tx: Sender<Msg>) -> Self {
        Self {
            out,
            tx,
            terminal: false,
            settings: None,
            process: None,
            argfile: None,
            vm: None,
            sources: Sources::default(),
            breakpoints: Breakpoints::default(),
            handles: Handles::default(),
            stopped: None,
            suspensions: 0,
            waiting_at_start: false,
            configured: false,
            pumps: 0,
            closing: None,
            finished: false,
            launched: false,
            exception_filters: vec!["uncaught".to_owned()],
            exception_request: None,
            step_request: None,
            watch: None,
            entry: None,
            hot: None,
        }
    }

    fn run(&mut self, rx: &Receiver<Msg>) {
        loop {
            let message = if let Some(since) = self.closing {
                if let Ok(message) = rx.recv_timeout(DRAIN.saturating_sub(since.elapsed())) {
                    message
                } else {
                    self.finish();
                    Msg::PumpDone
                }
            } else if let Ok(message) = rx.recv() {
                message
            } else {
                return;
            };
            let go_on = match message {
                Msg::Dap(request) => self.request(&request),
                Msg::DapClosed => {
                    self.shut_down(true);
                    false
                }
                Msg::Jdwp(Incoming::Events(set)) => {
                    self.events(&set);
                    true
                }
                Msg::Jdwp(Incoming::Closed) => {
                    self.closing.get_or_insert_with(Instant::now);
                    self.maybe_finish();
                    true
                }
                Msg::Output(category, text) => {
                    self.out.output(category, &text);
                    true
                }
                Msg::PumpDone => {
                    self.pumps = self.pumps.saturating_sub(1);
                    self.maybe_finish();
                    true
                }
            };
            if !go_on {
                return;
            }
        }
    }

    /// Answers one request of the editor; `false` when the session is over.
    fn request(&mut self, request: &Value) -> bool {
        match request["type"].as_str() {
            Some("request") => {}
            // The editor's answer to something the adapter asked: nothing depends on it.
            _ => return true,
        }
        let command = request["command"].as_str().unwrap_or_default().to_owned();
        let arguments = request.get("arguments").cloned().unwrap_or(Value::Null);
        let answer = match command.as_str() {
            "initialize" => Ok(self.initialize(&arguments)),
            "launch" => self.launch(&arguments),
            "attach" => self.attach(&arguments),
            "configurationDone" => self.configuration_done(),
            "setBreakpoints" => self.set_breakpoints(&arguments),
            "setExceptionBreakpoints" => self.set_exception_breakpoints(&arguments),
            "threads" => self.threads(),
            "stackTrace" => self.stack_trace(&arguments),
            "scopes" => self.scopes(&arguments),
            "variables" => self.variables(&arguments),
            "setVariable" => self.set_variable(&arguments),
            "evaluate" => self.evaluate(&arguments),
            "exceptionInfo" => self.exception_info(&arguments),
            "continue" => self.resume(&arguments),
            "next" => self.step(&arguments, crate::jdwp::Step::Over),
            "stepIn" => self.step(&arguments, crate::jdwp::Step::Into),
            "stepOut" => self.step(&arguments, crate::jdwp::Step::Out),
            "pause" => self.pause(&arguments),
            "terminate" => {
                // The program ends, and the end of the session is told as it always is.
                self.out.respond(request, Value::Null);
                self.end_program();
                return true;
            }
            "disconnect" => {
                let terminate = arguments
                    .get("terminateDebuggee")
                    .and_then(Value::as_bool)
                    .unwrap_or(self.launched);
                self.out.respond(request, Value::Null);
                self.shut_down(terminate);
                return false;
            }
            "cancel" => Ok(Value::Null),
            other => Err(format!("The Java debugger does not do \"{other}\".")),
        };
        match answer {
            Ok(body) => self.out.respond(request, body),
            Err(reason) => self.out.refuse(request, &reason),
        }
        if (command == "launch" || command == "attach") && self.vm.is_some() {
            self.out.event("initialized", Value::Null);
        }
        true
    }

    fn initialize(&mut self, arguments: &Value) -> Value {
        self.terminal = arguments
            .get("supportsRunInTerminalRequest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        json!({
            "supportsConfigurationDoneRequest": true,
            "supportsConditionalBreakpoints": true,
            "supportsHitConditionalBreakpoints": true,
            "supportsLogPoints": true,
            "supportsTerminateRequest": true,
            "supportsEvaluateForHovers": true,
            "supportsSetVariable": true,
            "supportsExceptionInfoRequest": true,
            "exceptionBreakpointFilters": [
                {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true},
                {"filter": "caught", "label": "Caught Exceptions", "default": false}
            ]
        })
    }

    /// Connects to the machine at `address` and gets ready to debug it.
    fn connect(&mut self, address: SocketAddr, attempts: u32) -> Result<(), String> {
        let (events_tx, events_rx) = mpsc::channel();
        let mut last = String::new();
        let mut connection = None;
        for _ in 0..attempts.max(1) {
            match Connection::connect(address, events_tx.clone()) {
                Ok(connected) => {
                    connection = Some(connected);
                    break;
                }
                Err(error) => {
                    last = error.to_string();
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        }
        let connection = connection.ok_or(last)?;
        self.adopt(&connection, events_rx)
    }

    /// Waits for the machine to connect to `listener` and gets ready to debug it; the
    /// program that was started for it, if it ends first, is not waited for any longer.
    fn accept(&mut self, listener: &TcpListener, wait: Duration) -> Result<(), String> {
        let (events_tx, events_rx) = mpsc::channel();
        let process = &mut self.process;
        let connection = Connection::accept(
            listener,
            wait,
            || process.as_mut().is_some_and(Process::has_ended),
            &events_tx,
        )
        .map_err(|error| {
            if let Some(process) = process.as_mut() {
                process.kill();
            }
            error.to_string()
        })?;
        self.adopt(&connection, events_rx)
    }

    /// Gets ready to debug the machine `connection` leads to, whose events come on
    /// `events_rx`.
    fn adopt(
        &mut self,
        connection: &Arc<Connection>,
        events_rx: Receiver<Incoming>,
    ) -> Result<(), String> {
        connection
            .learn_sizes()
            .map_err(|error| error.to_string())?;
        let forward = self.tx.clone();
        std::thread::spawn(move || {
            for incoming in events_rx {
                if forward.send(Msg::Jdwp(incoming)).is_err() {
                    return;
                }
            }
        });
        self.vm = Some(Vm::new(Arc::clone(connection)));
        Ok(())
    }

    fn launch(&mut self, arguments: &Value) -> Result<Value, String> {
        let settings = Settings::read(arguments)?;
        let jdk = settings.jdk()?;
        self.sources = Sources::new(source_roots(&settings));
        // The file stays for as long as the session: the program reads it as it starts, and
        // in a terminal that may be late.
        self.argfile = settings
            .needs_argfile()
            .then(|| launch::write_argfile(&settings.class_path_file()))
            .flatten();
        let argfile = self.argfile.as_ref().map(|file| file.to_path_buf());
        self.launched = true;
        let listener =
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let agent = Settings::agent(&address.to_string());
        if settings.console != "internalConsole" && self.terminal {
            self.launch_in_terminal(&settings, &jdk, &agent, argfile.as_deref());
            self.accept(&listener, launch::TERMINAL_TIMEOUT)?;
        } else {
            let words = settings.command_line(&agent, argfile.as_deref());
            self.process = Some(launch::start(&jdk, &settings, &words, &self.tx)?);
            self.pumps = 2;
            self.accept(&listener, launch::CONNECT_TIMEOUT)?;
        }
        if settings.stop_on_entry {
            self.stop_on_entry(&settings.main_class)?;
        }
        self.hot = Some(hot::Hot::new(&settings.class_path));
        self.settings = Some(settings);
        Ok(Value::Null)
    }

    /// Asks the editor to run the program, with the debug agent `agent`, in a terminal where
    /// it can be typed to.
    fn launch_in_terminal(
        &self,
        settings: &Settings,
        jdk: &crate::jdk::Jdk,
        agent: &str,
        argfile: Option<&std::path::Path>,
    ) {
        let words = settings.command_line(agent, argfile);
        let mut args = vec![jdk.java().display().to_string()];
        args.extend(words);
        self.out.ask(
            "runInTerminal",
            json!({
                "kind": "integrated",
                "title": settings.main_class,
                "cwd": settings.cwd.as_ref().map(|cwd| cwd.display().to_string()).unwrap_or_default(),
                "args": args,
                "env": settings.env,
            }),
        );
    }

    fn attach(&mut self, arguments: &Value) -> Result<Value, String> {
        let host = arguments
            .get("hostName")
            .and_then(Value::as_str)
            .unwrap_or("127.0.0.1");
        let port = arguments
            .get("port")
            .and_then(Value::as_u64)
            .and_then(|port| u16::try_from(port).ok())
            .ok_or("The configuration has no port to attach to.")?;
        let timeout = arguments
            .get("timeout")
            .and_then(Value::as_u64)
            .unwrap_or(30_000);
        let address = (host, port)
            .to_socket_addrs_first()
            .ok_or_else(|| format!("\"{host}\" is not an address."))?;
        let paths = arguments
            .get("sourcePaths")
            .and_then(Value::as_array)
            .map(|paths| {
                paths
                    .iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        let root = arguments
            .get("projectRoot")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let settings = Settings {
            source_paths: paths,
            project_root: root,
            ..Settings::default()
        };
        self.sources = Sources::new(source_roots(&settings));
        if arguments.get("listen").and_then(Value::as_bool) == Some(true) {
            // The machine was started to connect to the debugger, which waits at `address`.
            let listener = TcpListener::bind(address).map_err(|error| error.to_string())?;
            self.accept(&listener, Duration::from_millis(timeout))?;
        } else {
            self.connect(address, u32::try_from(timeout / 250).unwrap_or(120))?;
        }
        Ok(Value::Null)
    }

    fn configuration_done(&mut self) -> Result<Value, String> {
        self.configured = true;
        if self.waiting_at_start {
            self.waiting_at_start = false;
            self.vm_ref()?
                .conn
                .resume_all()
                .map_err(|error| error.to_string())?;
        }
        Ok(Value::Null)
    }

    fn vm_ref(&mut self) -> Result<&mut Vm, String> {
        self.vm
            .as_mut()
            .ok_or_else(|| "There is no program being debugged.".to_owned())
    }

    /// An inspector of the thread that stopped, at `frame` (the top one by default).
    fn inspector_for(
        &mut self,
        thread: ObjectId,
        frame: Option<inspect::Frame>,
    ) -> Result<Inspector<'_>, String> {
        let vm = self
            .vm
            .as_mut()
            .ok_or("There is no program being debugged.")?;
        Ok(Inspector { vm, thread, frame })
    }

    /// The end of the session is near or here: the machine has ended, or the editor left.
    fn shut_down(&mut self, terminate: bool) {
        if let Some(vm) = &self.vm {
            if terminate {
                let _ = vm.conn.exit(0);
            } else {
                // Leaves the program running, as it was found.
                self.breakpoints.clear_all(&vm.conn);
                if let Some(request) = self.step_request.take() {
                    let _ = vm.conn.clear_event(crate::jdwp::kind::STEP, request);
                }
                if self.stopped.is_some() || self.waiting_at_start {
                    let _ = vm.conn.resume_all();
                }
            }
            vm.conn.close();
        }
        if let Some(process) = self.process.as_mut().filter(|_| terminate) {
            process.kill();
        }
        self.vm = None;
    }

    /// Ends the program. What ends with it is told by the end of the connection; without one,
    /// at once.
    fn end_program(&mut self) {
        if let Some(process) = &mut self.process {
            process.kill();
        }
        match &self.vm {
            Some(vm) if !vm.conn.is_closed() => {
                let _ = vm.conn.exit(0);
            }
            _ => self.finish(),
        }
    }

    fn maybe_finish(&mut self) {
        if self.closing.is_some() && self.pumps == 0 {
            self.finish();
        }
    }

    /// Tells the editor the session is over.
    fn finish(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.closing = None;
        let code = self.process.as_mut().and_then(Process::exit_code);
        if self.launched {
            self.out
                .event("exited", json!({"exitCode": code.unwrap_or(0)}));
        }
        self.out.event("terminated", Value::Null);
        self.vm = None;
    }
}

/// Where the sources of a project are looked for: the folders named, else the project.
fn source_roots(settings: &Settings) -> Vec<PathBuf> {
    let mut roots = settings.source_paths.clone();
    roots.extend(settings.project_root.clone());
    roots.extend(settings.cwd.clone());
    roots.dedup();
    roots
}

/// An address of a name and a port, the first it has.
trait FirstAddress {
    fn to_socket_addrs_first(&self) -> Option<SocketAddr>;
}

impl FirstAddress for (&str, u16) {
    fn to_socket_addrs_first(&self) -> Option<SocketAddr> {
        use std::net::ToSocketAddrs as _;
        self.to_socket_addrs()
            .ok()?
            .find(SocketAddr::is_ipv4)
            .or_else(|| self.to_socket_addrs().ok()?.next())
    }
}
