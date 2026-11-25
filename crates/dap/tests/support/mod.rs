//! What the two kinds of test have in common: driving a session, and the sessions themselves.
//!
//! Each scenario is a plan to start with and a script that drives the session the way a person
//! at the debugger would. `real_adapters.rs` runs them against adapters that are installed;
//! `transcripts.rs` runs the same scripts against the recordings of those runs, so what a real
//! adapter said is checked in on every test run.

use std::path::Path;
use std::time::Duration;

use futures::StreamExt as _;
use futures::executor::block_on;
use serde_json::{Value, json};
use vireo_dap::protocol::{
    Continue, Evaluate, EvaluateArguments, ExceptionInfo, Next, Pause, Request, Scopes,
    ScopesArguments, StackFrame, StackTrace, StackTraceArguments, StepIn, StepOut, StoppedEvent,
    ThreadArguments, Threads, Variable, Variables, VariablesArguments,
};
use vireo_dap::session::{self, Plan};
use vireo_dap::{Breakpoint, Breakpoints, Client, Event, Events};

/// How long a session may take before its adapter is killed.
const LIMIT: Duration = Duration::from_secs(90);

/// A session in progress: the client, its events, and what the program printed.
pub struct Run {
    pub client: Client,
    events: Events,
    pub output: String,
    pub exited: Option<i64>,
}

impl Run {
    /// Starts the session `plan` on a connection.
    pub fn begin((client, events): (Client, Events), plan: Plan) -> Self {
        let watchdog = client.clone();
        std::thread::spawn(move || {
            std::thread::sleep(LIMIT);
            watchdog.kill();
        });
        block_on(session::start(&client, plan)).expect("the session starts");
        Self {
            client,
            events,
            output: String::new(),
            exited: None,
        }
    }

    /// Reads events until `done` is true of one, collecting what the program prints.
    pub fn until(&mut self, mut done: impl FnMut(&Event) -> bool) -> Event {
        loop {
            let event = block_on(self.events.next()).expect("the session goes on");
            if let Event::Output(output) = &event
                && output.category.as_deref() != Some("telemetry")
            {
                self.output.push_str(&output.output);
            }
            if let Event::Exited(code) = &event {
                self.exited = *code;
            }
            if done(&event) {
                return event;
            }
        }
    }

    /// The next stop, which must be of `reason`.
    pub fn stops(&mut self, reason: &str) -> StoppedEvent {
        let Event::Stopped(stop) = self.until(|event| {
            matches!(
                event,
                Event::Stopped(_) | Event::Terminated | Event::AdapterExited { .. }
            )
        }) else {
            panic!("the program ended while a stop for {reason} was expected");
        };
        assert_eq!(stop.reason, reason, "{stop:?}");
        stop
    }

    /// Waits for the program to end.
    pub fn terminates(&mut self) {
        self.until(|event| matches!(event, Event::Terminated));
    }

    /// Ends the session and waits for the adapter to go.
    pub fn end(mut self) {
        self.client.close(true);
        let _ = self.until(|event| matches!(event, Event::AdapterExited { .. }));
    }

    /// Asks `R`, one of the requests that move a thread, and returns without waiting.
    pub fn go<R: Request<Arguments = ThreadArguments>>(&self, thread: i64) {
        block_on(
            self.client
                .request::<R>(&ThreadArguments { thread_id: thread }),
        )
        .expect("the request is accepted");
    }

    /// Steps with `R`, and waits for the thread to stop again.
    pub fn step<R: Request<Arguments = ThreadArguments>>(&mut self, thread: i64) -> StoppedEvent {
        self.go::<R>(thread);
        self.stops("step")
    }

    pub fn threads(&self) -> Vec<vireo_dap::protocol::Thread> {
        block_on(self.client.request::<Threads>(&None))
            .expect("threads")
            .threads
    }

    pub fn top(&self, thread: i64) -> StackFrame {
        self.frames(thread).remove(0)
    }

    pub fn frames(&self, thread: i64) -> Vec<StackFrame> {
        block_on(self.client.request::<StackTrace>(&StackTraceArguments {
            thread_id: thread,
            start_frame: None,
            levels: Some(20),
        }))
        .expect("a stack")
        .stack_frames
    }

    /// The variables of the scope `scope` of `frame`.
    pub fn locals(&self, frame: i64, scope: &str) -> Vec<Variable> {
        let scopes = block_on(
            self.client
                .request::<Scopes>(&ScopesArguments { frame_id: frame }),
        )
        .expect("scopes")
        .scopes;
        let wanted = scopes
            .iter()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(scope))
            .unwrap_or_else(|| panic!("no scope {scope} in {scopes:?}"));
        self.children(wanted.variables_reference)
    }

    pub fn children(&self, reference: i64) -> Vec<Variable> {
        block_on(self.client.request::<Variables>(&VariablesArguments {
            variables_reference: reference,
        }))
        .expect("variables")
        .variables
    }

    pub fn evaluate(&self, frame: i64, expression: &str, context: &str) -> String {
        block_on(self.client.request::<Evaluate>(&EvaluateArguments {
            expression: expression.to_owned(),
            frame_id: Some(frame),
            context: context.to_owned(),
        }))
        .unwrap_or_else(|error| panic!("{expression}: {error}"))
        .result
    }
}

/// The variable called `name` among `variables`.
pub fn variable<'a>(variables: &'a [Variable], name: &str) -> &'a Variable {
    variables
        .iter()
        .find(|variable| variable.name == name)
        .unwrap_or_else(|| panic!("no variable {name} in {variables:?}"))
}

/// A plan for the adapter `adapter_id` that starts with `breakpoints`.
pub fn plan(adapter_id: &str, arguments: Value, breakpoints: Breakpoints) -> Plan {
    Plan {
        adapter_id: adapter_id.to_owned(),
        arguments,
        attach: false,
        breakpoints,
        exception_filters: None,
    }
}

fn python_arguments(program: &Path) -> Value {
    json!({
        "name": "app", "type": "python", "request": "launch",
        "program": program, "cwd": program.parent(), "console": "internalConsole",
        "stopOnEntry": false, "args": [],
    })
}

/// One session: how it starts, and what is done with it.
pub struct Scenario {
    /// What it is recorded as, which begins with the adapter it needs: `debugpy` or `codelldb`.
    pub name: &'static str,
    /// How the session starts, in the folder that has the sample programs.
    pub plan: fn(&Path) -> Plan,
    /// What is done once it has.
    pub drive: fn(Run, &Path),
}

/// Every session there is.
pub const SCENARIOS: [Scenario; 4] = [
    Scenario {
        name: "debugpy-session",
        plan: python_session_plan,
        drive: python_session,
    },
    Scenario {
        name: "debugpy-pause",
        plan: python_pause_plan,
        drive: python_pause,
    },
    Scenario {
        name: "debugpy-exception",
        plan: python_exception_plan,
        drive: python_exception,
    },
    Scenario {
        name: "codelldb-session",
        plan: rust_session_plan,
        drive: rust_session,
    },
];

/// Breakpoints on the line that calls `total` (so that stepping in has somewhere to go), on
/// its loop under a condition, and a logpoint on the first loop.
fn python_session_plan(work: &Path) -> Plan {
    let app = work.join("app.py");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&app, Breakpoint::new(32));
    breakpoints.set(
        &app,
        Breakpoint {
            condition: Some("item == 3".to_owned()),
            ..Breakpoint::new(14)
        },
    );
    breakpoints.set(
        &app,
        Breakpoint {
            log_message: Some("loop {i}".to_owned()),
            ..Breakpoint::new(29)
        },
    );
    plan("debugpy", python_arguments(&app), breakpoints)
}

fn python_session(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let threads = run.threads();
    assert!(threads.len() >= 2, "{threads:?}");
    let top = run.top(thread);
    assert_eq!((top.line, top.name.as_str()), (32, "main"));
    // Variables, and the nested ones of a dictionary that holds a list of objects.
    let locals = run.locals(top.id, "locals");
    assert_eq!(variable(&locals, "values").value, "[1, 2, 3, 4]");
    let data = variable(&locals, "data");
    assert!(data.variables_reference > 0);
    let fields = run.children(data.variables_reference);
    let points = run.children(variable(&fields, "'points'").variables_reference);
    let first = variable(&points, "0");
    let point = run.children(first.variables_reference);
    assert_eq!(variable(&point, "x").value, "1");
    // The three contexts an expression is read in.
    assert_eq!(run.evaluate(top.id, "len(values) + 1", "watch"), "5");
    assert_eq!(run.evaluate(top.id, "values[1]", "repl"), "2");
    assert_eq!(run.evaluate(top.id, "values", "hover"), "[1, 2, 3, 4]");

    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(
        (frames[0].name.as_str(), frames[1].name.as_str()),
        ("total", "main")
    );
    run.step::<Next>(thread);
    assert_eq!(run.top(thread).line, 13);

    // The conditional breakpoint skips the items before the one it names.
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, 14);
    assert_eq!(variable(&run.locals(top.id, "locals"), "item").value, "3");
    run.step::<StepOut>(thread);
    assert_eq!(run.top(thread).name, "main");
    // The logpoint printed instead of stopping, and so did the program.
    assert!(run.output.contains("loop 0"), "{}", run.output);
    assert!(run.output.contains("starting"));

    // The program ends with an exception nobody catches, which stops it.
    run.go::<Continue>(thread);
    let stop = run.stops("exception");
    let thread = stop.thread_id.expect("a thread");
    let info = block_on(
        run.client
            .request::<ExceptionInfo>(&ThreadArguments { thread_id: thread }),
    )
    .expect("exception info");
    assert_eq!(info.exception_id, "ValueError");
    let message = info.details.and_then(|details| details.message);
    assert_eq!(message.as_deref(), Some("boom"));
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("sum 10"), "{}", run.output);
    assert_eq!(run.exited, Some(1));
    run.end();
}

fn python_pause_plan(work: &Path) -> Plan {
    plan(
        "debugpy",
        python_arguments(&work.join("spin.py")),
        Breakpoints::default(),
    )
}

/// A program that never stops by itself, stopped from outside.
fn python_pause(mut run: Run, work: &Path) {
    let _ = work;
    std::thread::sleep(Duration::from_millis(500));
    let threads = run.threads();
    run.go::<Pause>(threads[0].id);
    let stop = run.stops("pause");
    let top = run.top(stop.thread_id.expect("a thread"));
    assert!(top.source.is_some() && top.line > 0, "{top:?}");
    run.end();
}

fn python_exception_plan(work: &Path) -> Plan {
    plan(
        "debugpy",
        python_arguments(&work.join("app.py")),
        Breakpoints::default(),
    )
}

/// An uncaught exception stops the program without any breakpoint being set.
fn python_exception(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("exception");
    assert!(
        stop.text.is_some() || stop.description.is_some(),
        "{stop:?}"
    );
    run.end();
}

fn rust_session_plan(work: &Path) -> Plan {
    let source = work.join("main.rs");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&source, Breakpoint::new(47));
    breakpoints.set(
        &source,
        Breakpoint {
            condition: Some("round == 2".to_owned()),
            ..Breakpoint::new(36)
        },
    );
    let arguments = json!({
        "name": "demo", "type": "lldb", "request": "launch", "program": work.join("demo.exe"),
        "cwd": work, "args": [], "stopOnEntry": false, "sourceLanguages": ["rust"],
    });
    plan("codelldb", arguments, breakpoints)
}

/// A native program: a conditional breakpoint, nested values, stepping and the program's own
/// output, which `CodeLLDB` does not send as events.
fn rust_session(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, 36, "{top:?}");
    assert_eq!(variable(&run.locals(top.id, "local"), "round").value, "2");
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, 47);
    let locals = run.locals(top.id, "local");
    let shape = variable(&locals, "shape");
    assert!(shape.variables_reference > 0, "{shape:?}");
    let fields = run.children(shape.variables_reference);
    assert_eq!(variable(&fields, "name").value.trim_matches('"'), "square");
    let corners = run.children(variable(&fields, "corners").variables_reference);
    assert!(corners.len() >= 4, "{corners:?}");
    run.step::<Next>(thread);
    run.step::<StepIn>(thread);
    assert!(run.frames(thread).len() >= 2);
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("square area 16"), "{}", run.output);
    run.end();
}

/// Attaches to a Python program that waits for a debugger, and pauses it. The program is
/// started by the caller.
pub fn attach_and_pause(connected: (Client, Events), work: &Path) -> Run {
    let _ = work;
    let attach = Plan {
        attach: true,
        ..plan(
            "debugpy",
            json!({"name": "attach", "type": "python", "request": "attach"}),
            Breakpoints::default(),
        )
    };
    let mut run = Run::begin(connected, attach);
    std::thread::sleep(Duration::from_millis(300));
    let threads = run.threads();
    run.go::<Pause>(threads[0].id);
    run.stops("pause");
    run
}
