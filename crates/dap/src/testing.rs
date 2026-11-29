//! An in-process debug adapter that speaks the protocol over pipes, and the tests that use it.

use std::io::{BufReader, PipeReader, PipeWriter, Write, pipe};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use futures::executor::block_on;
use serde_json::{Value, json};
use vireo_lsp::{Frame, encode_frame, read_frame};

use crate::protocol::{
    Continue, Evaluate, EvaluateArguments, Event, Scopes, ScopesArguments, StackTrace,
    StackTraceArguments, ThreadArguments, Threads, Variables, VariablesArguments,
};
use crate::session::{self, Plan};
use crate::{Breakpoint, Breakpoints, Client, DapError, Direction, Events};

/// How the fake adapter behaves.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one switch for each behavior"
)]
#[derive(Clone, Default)]
pub(crate) struct Script {
    /// Answers `launch` with an error.
    pub fail_launch: bool,
    /// Stops at the first line once the program runs.
    pub stop_on_entry: bool,
    /// Does not say it can cancel requests.
    pub no_cancel: bool,
    /// Never answers `evaluate`, so a request stays in flight.
    pub hang_evaluate: bool,
    /// Ends the connection when it sees `evaluate`, as a crashing adapter does.
    pub crash_on_evaluate: bool,
    /// Offers exceptions to stop on, the uncaught ones by default, and says more is possible
    /// while the program is launched.
    pub exceptions: bool,
    /// Can end the program with `terminate`.
    pub terminate: bool,
    /// Asks something of the editor once the program runs: the command and its arguments.
    pub asks: Option<(&'static str, Value)>,
}

/// What the fake adapter was sent, as `command` names and `arguments`.
pub(crate) struct Fake {
    pub received: Arc<Mutex<Vec<Value>>>,
}

impl Fake {
    /// The commands received so far.
    pub fn commands(&self) -> Vec<String> {
        self.received
            .lock()
            .map(|received| {
                received
                    .iter()
                    .filter_map(|message| message["command"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }
}

struct Peer {
    reader: BufReader<PipeReader>,
    writer: PipeWriter,
    seq: i64,
}

impl Peer {
    fn recv(&mut self) -> Option<Value> {
        loop {
            match read_frame(&mut self.reader) {
                Ok(Frame::Message(body)) => return serde_json::from_slice(&body).ok(),
                Ok(Frame::Malformed(_)) => {}
                Ok(Frame::Eof) | Err(_) => return None,
            }
        }
    }

    fn send(&mut self, mut message: Value) {
        self.seq += 1;
        message["seq"] = json!(self.seq);
        // The client may be gone already, in tests that end abruptly.
        let _ = self
            .writer
            .write_all(&encode_frame(&message))
            .and_then(|()| self.writer.flush());
    }

    fn respond(&mut self, request: &Value, body: Value) {
        let mut message = json!({
            "type": "response", "request_seq": request["seq"], "success": true,
            "command": request["command"],
        });
        message["body"] = body;
        self.send(message);
    }

    fn fail(&mut self, request: &Value, message: &str) {
        self.send(json!({
            "type": "response", "request_seq": request["seq"], "success": false,
            "command": request["command"], "message": message,
        }));
    }

    /// Asks the editor for something, as the adapter's own request.
    fn ask(&mut self, command: &str, arguments: &Value) {
        self.send(json!({
            "type": "request", "command": command, "arguments": arguments,
        }));
    }

    fn event(&mut self, name: &str, body: Value) {
        let mut message = json!({"type": "event", "event": name});
        message["body"] = body;
        self.send(message);
    }
}

/// Runs a fake adapter and connects a client to it. Every message is logged.
pub(crate) fn connect(script: Script) -> (Client, Events, Fake, Arc<Mutex<Vec<String>>>) {
    let (client_in, server_out) = pipe().expect("a pipe");
    let (server_in, client_out) = pipe().expect("a pipe");
    let received = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&received);
    std::thread::spawn(move || {
        let mut peer = Peer {
            reader: BufReader::new(server_in),
            writer: server_out,
            seq: 0,
        };
        run(&script, &mut peer, &seen);
    });
    let traffic = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&traffic);
    let log: crate::LogSink = Arc::new(move |direction, text| {
        let arrow = match direction {
            Direction::Sent => "->",
            Direction::Received => "<-",
            Direction::AdapterError => "!!",
        };
        if let Ok(mut lines) = sink.lock() {
            lines.push(format!("{arrow} {text}"));
        }
    });
    let (client, events) =
        Client::connect("fake", client_in, client_out, Some(log)).expect("a client");
    let fake = Fake { received };
    (client, events, fake, traffic)
}

/// What the fake adapter says it can do.
fn capabilities_of(script: &Script) -> Value {
    json!({
        "supportsConfigurationDoneRequest": true,
        "supportsConditionalBreakpoints": true,
        "supportsCancelRequest": !script.no_cancel,
        "supportsTerminateRequest": script.terminate,
        "exceptionBreakpointFilters": if script.exceptions {
            json!([
                {"filter": "raised", "label": "Raised Exceptions", "default": false},
                {"filter": "uncaught", "label": "Uncaught Exceptions", "default": true},
            ])
        } else {
            json!([])
        },
    })
}

fn run(script: &Script, peer: &mut Peer, seen: &Mutex<Vec<Value>>) {
    let mut held_launch = None;
    let mut next_id = 0;
    while let Some(request) = peer.recv() {
        if let Ok(mut seen) = seen.lock() {
            seen.push(request.clone());
        }
        if request["type"] == "response" {
            // What the editor said to a request of the adapter.
            continue;
        }
        match request["command"].as_str().unwrap_or_default() {
            "initialize" => peer.respond(&request, capabilities_of(script)),
            "launch" | "attach" if script.fail_launch => {
                peer.fail(&request, "the program does not exist");
            }
            "launch" | "attach" => {
                held_launch = Some(request);
                if script.exceptions {
                    peer.event(
                        "capabilities",
                        json!({"capabilities": {"supportsExceptionInfoRequest": true}}),
                    );
                }
                peer.event("initialized", Value::Null);
            }
            "setExceptionBreakpoints" => peer.respond(&request, json!({})),
            "setBreakpoints" => {
                let lines = request["arguments"]["breakpoints"].as_array().map_or_else(
                    Vec::new,
                    |breakpoints| {
                        breakpoints
                            .iter()
                            .map(|b| b["line"].clone())
                            .collect::<Vec<_>>()
                    },
                );
                let answers: Vec<Value> = lines
                    .into_iter()
                    .map(|line| {
                        next_id += 1;
                        json!({"id": next_id, "verified": true, "line": line})
                    })
                    .collect();
                peer.respond(&request, json!({"breakpoints": answers}));
            }
            "configurationDone" => {
                peer.respond(&request, Value::Null);
                if let Some(launch) = held_launch.take() {
                    peer.respond(&launch, Value::Null);
                }
                if let Some((command, arguments)) = &script.asks {
                    peer.ask(command, arguments);
                }
                if script.stop_on_entry {
                    peer.event(
                        "stopped",
                        json!({"reason": "entry", "threadId": 1, "allThreadsStopped": true}),
                    );
                }
            }
            "threads" => peer.respond(&request, json!({"threads": [{"id": 1, "name": "main"}]})),
            "stackTrace" => peer.respond(
                &request,
                json!({"stackFrames": [
                    {"id": 10, "name": "main", "line": 3, "column": 1,
                     "source": {"name": "main.rs", "path": "/work/main.rs"}},
                ], "totalFrames": 1}),
            ),
            "scopes" => peer.respond(
                &request,
                json!({"scopes": [{"name": "Locals", "variablesReference": 100}]}),
            ),
            "variables" => peer.respond(
                &request,
                json!({"variables": [
                    {"name": "x", "value": "42", "type": "i32", "variablesReference": 0},
                    {"name": "point", "value": "Point", "variablesReference": 101},
                ]}),
            ),
            "evaluate" if script.crash_on_evaluate => return,
            "evaluate" if script.hang_evaluate => {}
            "evaluate" => peer.respond(&request, json!({"result": "7", "variablesReference": 0})),
            "continue" => {
                peer.respond(&request, json!({"allThreadsContinued": true}));
                peer.event("terminated", Value::Null);
            }
            "cancel" | "terminate" => peer.respond(&request, Value::Null),
            "disconnect" => {
                peer.respond(&request, Value::Null);
                return;
            }
            _ => peer.fail(&request, "unsupported"),
        }
    }
}

fn plan(breakpoints: Breakpoints) -> Plan {
    Plan {
        adapter_id: "fake".to_owned(),
        arguments: json!({"program": "demo"}),
        attach: false,
        breakpoints,
        exception_filters: None,
    }
}

fn some_breakpoints() -> Breakpoints {
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&PathBuf::from("/work/main.rs"), Breakpoint::new(3));
    breakpoints.set(&PathBuf::from("/work/main.rs"), Breakpoint::new(8));
    breakpoints
}

#[test]
fn the_handshake_sends_breakpoints_before_the_program_runs() {
    let (client, mut events, fake, _) = connect(Script {
        stop_on_entry: true,
        ..Script::default()
    });

    let started = block_on(session::start(&client, plan(some_breakpoints()))).expect("started");

    assert_eq!(
        fake.commands(),
        [
            "initialize",
            "launch",
            "setBreakpoints",
            "configurationDone"
        ]
    );
    assert!(started.capabilities.supports_configuration_done_request);
    assert_eq!(started.placed.len(), 1);
    assert_eq!(started.placed[0].1.len(), 2);
    assert!(
        started.placed[0]
            .1
            .iter()
            .all(|breakpoint| breakpoint.verified)
    );
    let mut seen = Vec::new();
    while let Some(event) = block_on(events.next()) {
        let stopped = matches!(event, Event::Stopped(_));
        seen.push(event);
        if stopped {
            break;
        }
    }
    assert_eq!(seen[0], Event::Initialized);
    assert!(matches!(&seen[1], Event::Stopped(stop) if stop.reason == "entry"));
    client.close(true);
}

/// The `filters` of every `setExceptionBreakpoints` the fake was sent.
fn exception_requests(fake: &Fake) -> Vec<Value> {
    let received = fake.received.lock().expect("lock").clone();
    received
        .iter()
        .filter(|message| message["command"] == "setExceptionBreakpoints")
        .map(|message| message["arguments"]["filters"].clone())
        .collect()
}

#[test]
fn the_exceptions_an_adapter_stops_on_by_default_are_turned_on_before_the_program_runs() {
    let (client, _events, fake, _) = connect(Script {
        exceptions: true,
        ..Script::default()
    });

    let started = block_on(session::start(&client, plan(some_breakpoints()))).expect("started");

    assert_eq!(
        fake.commands(),
        [
            "initialize",
            "launch",
            "setBreakpoints",
            "setExceptionBreakpoints",
            "configurationDone"
        ]
    );
    assert_eq!(exception_requests(&fake), [json!(["uncaught"])]);
    // What the adapter said while launching is known by the time the handshake ends.
    assert!(started.capabilities.supports_exception_info_request);
    assert_eq!(started.capabilities.exception_breakpoint_filters.len(), 2);
    client.close(true);
}

#[test]
fn the_exceptions_that_were_chosen_replace_the_defaults() {
    let (client, _events, fake, _) = connect(Script {
        exceptions: true,
        ..Script::default()
    });
    let chosen = Plan {
        exception_filters: Some(vec!["raised".to_owned(), "uncaught".to_owned()]),
        ..plan(Breakpoints::default())
    };

    block_on(session::start(&client, chosen)).expect("started");

    assert_eq!(exception_requests(&fake), [json!(["raised", "uncaught"])]);
    client.close(true);
}

#[test]
fn an_adapter_with_no_exceptions_to_offer_is_not_asked_about_them() {
    let (client, _events, fake, _) = connect(Script::default());

    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    assert_eq!(exception_requests(&fake), Vec::<Value>::new());
    client.close(true);
}

#[test]
fn a_launch_the_adapter_refuses_ends_the_start_with_its_reason() {
    let (client, _events, _fake, _) = connect(Script {
        fail_launch: true,
        ..Script::default()
    });

    let error = block_on(session::start(&client, plan(Breakpoints::default())))
        .expect_err("the launch is refused");

    assert_eq!(
        error,
        DapError::Response {
            command: "launch".to_owned(),
            message: "the program does not exist".to_owned(),
        }
    );
}

#[test]
fn a_stopped_program_is_inspected_down_to_its_variables() {
    let (client, _events, _fake, _) = connect(Script::default());
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    let threads = block_on(client.request::<Threads>(&None)).expect("threads");
    let stack = block_on(client.request::<StackTrace>(&StackTraceArguments {
        thread_id: threads.threads[0].id,
        start_frame: None,
        levels: Some(20),
    }))
    .expect("a stack");
    let frame = &stack.stack_frames[0];
    let scopes = block_on(client.request::<Scopes>(&ScopesArguments { frame_id: frame.id }))
        .expect("scopes");
    let variables = block_on(client.request::<Variables>(&VariablesArguments {
        variables_reference: scopes.scopes[0].variables_reference,
    }))
    .expect("variables");
    let value = block_on(client.request::<Evaluate>(&EvaluateArguments {
        expression: "x + 1".to_owned(),
        frame_id: Some(frame.id),
        context: "repl".to_owned(),
    }))
    .expect("a value");

    assert_eq!((frame.name.as_str(), frame.line), ("main", 3));
    assert_eq!(variables.variables[0].value, "42");
    assert_eq!(variables.variables[0].type_name.as_deref(), Some("i32"));
    assert!(variables.variables[1].variables_reference > 0);
    assert_eq!(value.result, "7");
    client.close(true);
}

#[test]
fn dropping_a_request_in_flight_asks_the_adapter_to_cancel_it() {
    let (client, _events, fake, _) = connect(Script {
        hang_evaluate: true,
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");
    let call = client.request::<Evaluate>(&EvaluateArguments {
        expression: "slow()".to_owned(),
        frame_id: None,
        context: "hover".to_owned(),
    });

    drop(call);
    // A request that follows is answered, which means the cancellation went before it.
    block_on(client.request::<Threads>(&None)).expect("threads");

    let received = fake.received.lock().expect("lock").clone();
    let cancel = received
        .iter()
        .find(|message| message["command"] == "cancel")
        .expect("a cancel request");
    let evaluate = received
        .iter()
        .find(|message| message["command"] == "evaluate")
        .expect("the evaluate request");
    assert_eq!(cancel["arguments"]["requestId"], evaluate["seq"]);
    client.close(true);
}

#[test]
fn an_adapter_that_cannot_cancel_is_not_asked_to() {
    let (client, _events, fake, _) = connect(Script {
        hang_evaluate: true,
        no_cancel: true,
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    drop(client.request::<Evaluate>(&EvaluateArguments {
        expression: "slow()".to_owned(),
        frame_id: None,
        context: "hover".to_owned(),
    }));
    block_on(client.request::<Threads>(&None)).expect("threads");

    assert!(!fake.commands().contains(&"cancel".to_owned()));
    client.close(true);
}

#[test]
fn a_crashing_adapter_fails_what_is_pending_and_ends_the_events() {
    let (client, mut events, _fake, _) = connect(Script {
        crash_on_evaluate: true,
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    let outcome = block_on(client.request::<Evaluate>(&EvaluateArguments {
        expression: "x".to_owned(),
        frame_id: None,
        context: "repl".to_owned(),
    }));

    assert_eq!(outcome.expect_err("no answer"), DapError::AdapterExited);
    let mut last = None;
    while let Some(event) = block_on(events.next()) {
        last = Some(event);
    }
    assert!(matches!(last, Some(Event::AdapterExited { .. })));
    // Asking again does not hang either.
    let again = block_on(client.request::<Continue>(&ThreadArguments { thread_id: 1 }));
    assert_eq!(again.expect_err("gone"), DapError::AdapterExited);
}

#[test]
fn the_traffic_is_logged_in_both_directions() {
    let (client, _events, _fake, traffic) = connect(Script::default());
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    std::thread::sleep(Duration::from_millis(20));
    let lines = traffic.lock().expect("lock").clone();

    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("-> ") && line.contains("\"initialize\""))
    );
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("<- ") && line.contains("\"initialized\""))
    );
    client.close(true);
}

#[test]
fn an_adapter_that_is_not_installed_is_reported_by_name() {
    let command = crate::AdapterCommand {
        program: PathBuf::from("vireo-no-such-adapter"),
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
        connection: crate::Connection::Stdio,
    };

    let error = Client::spawn(&command, None).err();

    assert_eq!(
        error,
        Some(DapError::NotFound("vireo-no-such-adapter".to_owned()))
    );
}

/// The messages the fake got, of the type `kind`, that are about `command`.
fn received_of(fake: &Fake, kind: &str, command: &str) -> Vec<Value> {
    let received = fake.received.lock().expect("lock").clone();
    received
        .into_iter()
        .filter(|message| message["type"] == kind && message["command"] == command)
        .collect()
}

/// The answers the editor gave to the requests of `command` that the fake made; waits for the
/// first, which a thread of the editor sends.
fn answers_to(fake: &Fake, command: &str) -> Vec<Value> {
    for _ in 0..200 {
        let answers = received_of(fake, "response", command);
        if !answers.is_empty() {
            return answers;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the editor never answered {command}");
}

/// Waits until the fake has been sent `command`, which takes a moment where a thread does it.
fn wait_for(fake: &Fake, command: &str) {
    for _ in 0..200 {
        if fake.commands().iter().any(|known| known == command) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the fake adapter was never sent {command}");
}

#[test]
fn the_program_is_asked_to_end_before_the_session_is() {
    let (client, _events, fake, _) = connect(Script {
        terminate: true,
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    client.close(true);
    wait_for(&fake, "disconnect");

    let commands = fake.commands();
    let at = |command: &str| commands.iter().position(|known| known == command);
    assert!(at("terminate") < at("disconnect"), "{commands:?}");
    assert!(at("terminate").is_some());
}

#[test]
fn only_a_program_that_is_ended_with_the_session_is_asked_to_end() {
    let (attached, _events, fake, _) = connect(Script {
        terminate: true,
        ..Script::default()
    });
    block_on(session::start(&attached, plan(Breakpoints::default()))).expect("started");
    attached.close(false);
    wait_for(&fake, "disconnect");
    assert!(!fake.commands().contains(&"terminate".to_owned()));

    let (client, _events, fake, _) = connect(Script::default());
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");
    client.close(true);
    wait_for(&fake, "disconnect");
    // An adapter that cannot terminate is not asked to.
    assert!(!fake.commands().contains(&"terminate".to_owned()));
}

/// The next event of `events` that is not about the handshake.
fn next_request(events: &mut Events) -> Event {
    loop {
        let event = block_on(events.next()).expect("an event");
        if !matches!(event, Event::Initialized | Event::Capabilities(_)) {
            return event;
        }
    }
}

#[test]
fn a_request_for_another_session_reaches_the_editor_and_is_answered() {
    let (client, mut events, fake, _) = connect(Script {
        asks: Some((
            "startDebugging",
            json!({"request": "launch", "configuration": {"name": "child", "type": "pwa-node"}}),
        )),
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");

    let Event::StartDebugging(request) = next_request(&mut events) else {
        panic!("a request for a session");
    };
    assert!(!request.arguments.attach());
    assert_eq!(request.arguments.name(), Some("child"));
    request.succeed(json!({"ok": true}));

    let answers = answers_to(&fake, "startDebugging");
    assert_eq!(answers[0]["success"], true);
    assert_eq!(answers[0]["body"], json!({"ok": true}));
    client.close(true);
}

#[test]
fn what_the_editor_does_not_do_is_refused_and_so_is_a_request_nobody_answered() {
    let (client, mut events, fake, _) = connect(Script {
        asks: Some((
            "runInTerminal",
            json!({"cwd": "/work", "args": ["node", "app.js"]}),
        )),
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");
    let Event::RunInTerminal(request) = next_request(&mut events) else {
        panic!("a request for a terminal");
    };
    assert_eq!(request.arguments.args, ["node", "app.js"]);

    // Dropped without an answer: the adapter does not wait for ever.
    drop(request);

    let answers = answers_to(&fake, "runInTerminal");
    assert_eq!(answers[0]["success"], false);
    client.close(true);

    let (client, _events, fake, _) = connect(Script {
        asks: Some(("startTheMoon", json!({}))),
        ..Script::default()
    });
    block_on(session::start(&client, plan(Breakpoints::default()))).expect("started");
    let answers = answers_to(&fake, "startTheMoon");
    assert_eq!(answers[0]["success"], false);
    assert!(
        answers[0]["message"]
            .as_str()
            .is_some_and(|message| message.contains("not supported"))
    );
    client.close(true);
}

#[test]
fn another_session_is_opened_the_way_the_adapter_was_connected() {
    let (client, _events, _fake, _) = connect(Script::default());
    assert!(client.open_session(None).is_err());
    let opened = Arc::new(Mutex::new(0));
    let counted = Arc::clone(&opened);
    client.set_opener(Arc::new(move |_| {
        *counted.lock().expect("lock") += 1;
        let (client, events, _, _) = connect(Script::default());
        Ok((client, events))
    }));

    let (second, _events) = client.open_session(None).expect("a second session");

    assert_eq!(*opened.lock().expect("lock"), 1);
    // The session asks for one in turn, as a worker of a test runner's program does.
    let (third, _events) = second.open_session(None).expect("a session of the second");
    assert_eq!(*opened.lock().expect("lock"), 2);
    third.close(true);
    second.close(true);
    client.close(true);
}
