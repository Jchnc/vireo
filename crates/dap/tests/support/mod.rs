//! What the two kinds of test have in common: driving a session, and the sessions themselves.
//!
//! Each scenario is a plan to start with and a script that drives the session the way a person
//! at the debugger would. `real_adapters.rs` runs them against adapters that are installed;
//! `transcripts.rs` runs the same scripts against the recordings of those runs, so what a real
//! adapter said is checked in on every test run.
//!
//! A session may have children: when the adapter asks for one with `startDebugging`, the
//! [`Run`] opens another connection and starts it, as the editor does, and the stops of every
//! connection are read from one place.

use std::collections::{BTreeSet, VecDeque};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use futures::executor::block_on;
use serde_json::{Value, json};
use vireo_dap::protocol::{
    Continue, Evaluate, EvaluateArguments, ExceptionInfo, Next, Pause, Request, Restart,
    RestartArguments, Scopes, ScopesArguments, SetVariable, SetVariableArguments, StackFrame,
    StackTrace, StackTraceArguments, StartDebuggingArguments, StepIn, StepOut, StoppedEvent,
    ThreadArguments, Threads, Variable, Variables, VariablesArguments,
};
use vireo_dap::session::{self, Plan};
use vireo_dap::{
    AdapterKind, Breakpoint, Breakpoints, Client, Event, Events, LaunchConfig, LogSink, Reverse,
};

/// How long a session may take before its adapter is killed.
const LIMIT: Duration = Duration::from_secs(90);

/// What a session's connections report, in the order it comes: an event, and which connection
/// it is of (the first is the session's own); and that the start of the session ended.
enum Message {
    Event(usize, Event),
    Started,
}

/// How a run goes about the things the adapter asks of the editor.
pub struct Options {
    /// The logs of the children of a session, which are the ones recorded: asked for the child
    /// with this number, from one.
    pub logs: Box<dyn Fn(usize) -> Option<LogSink>>,
    /// Whether the programs the adapter asks for with `runInTerminal` are run, which they are
    /// when the adapter is real and are not when it is replayed.
    pub run_programs: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            logs: Box::new(|_| None),
            run_programs: false,
        }
    }
}

/// A session in progress: its connections, their events, and what the program printed.
pub struct Run {
    /// The session's own connection.
    pub root: Client,
    /// Every connection, the session's own first, then its children in the order they came.
    targets: Vec<Client>,
    /// The connection that stopped last, which the questions are asked of.
    focus: usize,
    events: mpsc::UnboundedReceiver<Message>,
    sender: mpsc::UnboundedSender<Message>,
    /// What came while the session started, to be read once it has.
    inbox: VecDeque<(usize, Event)>,
    plan: Plan,
    options: Options,
    /// The children that are starting.
    starting: Vec<JoinHandle<()>>,
    /// The programs the adapter asked the editor to run.
    programs: Vec<Child>,
    pub output: String,
    pub exited: Option<i64>,
    /// The connections that have said the program has ended.
    terminated: BTreeSet<usize>,
}

impl Drop for Run {
    fn drop(&mut self) {
        // A test that fails must not leave the program it debugs running.
        self.root.close(true);
        std::thread::sleep(Duration::from_millis(600));
        for program in &mut self.programs {
            let _ = program.kill();
            let _ = program.wait();
        }
    }
}

/// Passes the events of the connection `index` on, until it ends.
fn forward(mut events: Events, index: usize, sender: mpsc::UnboundedSender<Message>) {
    std::thread::spawn(move || {
        while let Some(event) = block_on(events.next()) {
            if sender.unbounded_send(Message::Event(index, event)).is_err() {
                return;
            }
        }
    });
}

impl Run {
    /// Starts the session `plan` on a connection.
    pub fn begin(connected: (Client, Events), plan: Plan) -> Self {
        Self::begin_with(connected, plan, Options::default())
    }

    /// Starts the session `plan` on a connection, as `options` say.
    pub fn begin_with((client, events): (Client, Events), plan: Plan, options: Options) -> Self {
        let watchdog = client.clone();
        std::thread::spawn(move || {
            std::thread::sleep(LIMIT);
            watchdog.kill();
        });
        let (sender, receiver) = mpsc::unbounded();
        forward(events, 0, sender.clone());
        let mut run = Self {
            root: client.clone(),
            targets: vec![client.clone()],
            focus: 0,
            events: receiver,
            sender,
            inbox: VecDeque::new(),
            plan: plan.clone(),
            options,
            starting: Vec::new(),
            programs: Vec::new(),
            output: String::new(),
            exited: None,
            terminated: BTreeSet::new(),
        };
        // The adapter may ask for a child before it lets the session start, so the events
        // are read meanwhile.
        let starter = run.sender.clone();
        std::thread::spawn(move || {
            block_on(session::start(&client, plan)).expect("the session starts");
            let _ = starter.unbounded_send(Message::Started);
        });
        while !run.take() {}
        run
    }

    /// The next thing the connections say, answering the requests of the adapter on the way;
    /// whether it is that the session started.
    fn take(&mut self) -> bool {
        match block_on(self.events.next()).expect("the session goes on") {
            Message::Started => true,
            Message::Event(from, event) => {
                self.answer(from, &event);
                self.inbox.push_back((from, event));
                false
            }
        }
    }

    /// Does what the adapter asks of the editor, which an event of `from` carries.
    fn answer(&mut self, from: usize, event: &Event) {
        match event {
            Event::StartDebugging(request) => self.open_child(from, request),
            Event::RunInTerminal(request) if self.options.run_programs => {
                let program = request.arguments.args.first().expect("a program");
                // CodeLLDB sends no folder, and leaves the program to run where it is launched.
                let cwd = match request.arguments.cwd.as_str() {
                    "" => self.plan.arguments["cwd"].as_str().unwrap_or("."),
                    cwd => cwd,
                };
                let mut command = Command::new(program);
                command
                    .args(&request.arguments.args[1..])
                    .current_dir(cwd)
                    .stdin(Stdio::null());
                for (name, value) in request.arguments.env.iter().flatten() {
                    match value {
                        Value::String(value) => command.env(name, value),
                        _ => command.env_remove(name),
                    };
                }
                let child = command.spawn().expect("the program runs");
                request.succeed(json!({"processId": child.id()}));
                self.programs.push(child);
            }
            Event::RunInTerminal(request) => request.succeed(json!({"processId": 0})),
            _ => {}
        }
    }

    /// Opens and starts the session `request` of `parent` asks for.
    fn open_child(&mut self, parent: usize, request: &Reverse<StartDebuggingArguments>) {
        let log = (self.options.logs)(self.targets.len());
        let (client, events) = self.targets[parent]
            .open_session(log)
            .expect("a connection for the child");
        forward(events, self.targets.len(), self.sender.clone());
        self.targets.push(client.clone());
        request.succeed(json!({}));
        let plan = Plan {
            arguments: request.arguments.configuration.clone(),
            attach: request.arguments.attach(),
            ..self.plan.clone()
        };
        self.starting.push(std::thread::spawn(move || {
            block_on(session::start(&client, plan)).expect("the child starts");
        }));
    }

    /// Waits until the session has `count` children, and they have started; the questions are
    /// asked of the newest from then on.
    pub fn settles_with(&mut self, count: usize) {
        while self.targets.len() <= count {
            let (from, event) = self.next();
            self.read(from, &event);
        }
        for starting in self.starting.drain(..) {
            starting.join().expect("the child started");
        }
        // The newest child is the one that is debugged.
        self.focus = self.targets.len() - 1;
    }

    fn next(&mut self) -> (usize, Event) {
        loop {
            if let Some(next) = self.inbox.pop_front() {
                return next;
            }
            let _ = self.take();
        }
    }

    /// Takes in what an event says of the program's output and end.
    fn read(&mut self, from: usize, event: &Event) {
        if matches!(event, Event::Terminated) {
            self.terminated.insert(from);
        }
        if let Event::Output(output) = event
            && output.category.as_deref() != Some("telemetry")
        {
            self.output.push_str(&output.output);
        }
        if let Event::Exited(code) = event {
            self.exited = *code;
        }
    }

    /// The connection the questions are asked of: the one that stopped last.
    pub fn client(&self) -> &Client {
        &self.targets[self.focus]
    }

    /// Reads events until `done` is true of one, collecting what the program prints.
    pub fn until(&mut self, mut done: impl FnMut(&Event) -> bool) -> Event {
        self.until_from(|_, event| done(event)).1
    }

    /// Like [`until`](Self::until), knowing which connection the event is of.
    fn until_from(&mut self, mut done: impl FnMut(usize, &Event) -> bool) -> (usize, Event) {
        loop {
            let (from, event) = self.next();
            self.read(from, &event);
            if done(from, &event) {
                return (from, event);
            }
        }
    }

    /// The next stop, which must be of `reason`, and the connection the questions are asked of
    /// from then on.
    ///
    /// The end of a connection that is not the one being debugged, nor the session's own, is not
    /// the end of the program: it is a program that was started over, whose end may be heard
    /// after the new one has begun.
    pub fn stops(&mut self, reason: &str) -> StoppedEvent {
        let debugged = self.focus;
        let (from, event) = self.until_from(|from, event| {
            matches!(event, Event::Stopped(_))
                || (matches!(event, Event::Terminated | Event::AdapterExited { .. })
                    && (from == 0 || from == debugged))
        });
        let Event::Stopped(stop) = event else {
            panic!("the program ended while a stop for {reason} was expected");
        };
        assert_eq!(stop.reason, reason, "{stop:?}");
        self.focus = from;
        stop
    }

    /// Waits for the session to end, which is when every one of its connections has said so.
    ///
    /// The session's own connection ends after its children do, but the connections are read
    /// apart, so that what a child printed last may reach the [`Run`] after the end of the
    /// session does; the session is not over until the child has said it is.
    pub fn terminates(&mut self) {
        while !(0..self.targets.len()).all(|connection| self.terminated.contains(&connection)) {
            let (from, event) = self.next();
            self.read(from, &event);
        }
    }

    /// Ends the session and waits for the adapter to go.
    pub fn end(mut self) {
        self.root.close(true);
        self.until_from(|from, event| from == 0 && matches!(event, Event::AdapterExited { .. }));
    }

    /// Asks `R`, one of the requests that move a thread, and returns without waiting.
    pub fn go<R: Request<Arguments = ThreadArguments>>(&self, thread: i64) {
        block_on(
            self.client()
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
        block_on(self.client().request::<Threads>(&None))
            .expect("threads")
            .threads
    }

    pub fn top(&self, thread: i64) -> StackFrame {
        self.frames(thread).remove(0)
    }

    pub fn frames(&self, thread: i64) -> Vec<StackFrame> {
        block_on(self.client().request::<StackTrace>(&StackTraceArguments {
            thread_id: thread,
            start_frame: None,
            levels: Some(20),
        }))
        .expect("a stack")
        .stack_frames
    }

    /// The variables of the scope `scope` of `frame`.
    pub fn locals(&self, frame: i64, scope: &str) -> Vec<Variable> {
        self.children(self.scope(frame, scope))
    }

    /// What stands for the scope `scope` of `frame`.
    pub fn scope(&self, frame: i64, scope: &str) -> i64 {
        let scopes = block_on(
            self.client()
                .request::<Scopes>(&ScopesArguments { frame_id: frame }),
        )
        .expect("scopes")
        .scopes;
        let wanted = scopes
            .iter()
            .find(|candidate| {
                candidate
                    .name
                    .to_ascii_lowercase()
                    .starts_with(&scope.to_ascii_lowercase())
            })
            .unwrap_or_else(|| panic!("no scope {scope} in {scopes:?}"));
        wanted.variables_reference
    }

    pub fn children(&self, reference: i64) -> Vec<Variable> {
        block_on(self.client().request::<Variables>(&VariablesArguments {
            variables_reference: reference,
        }))
        .expect("variables")
        .variables
    }

    pub fn evaluate(&self, frame: i64, expression: &str, context: &str) -> String {
        block_on(self.client().request::<Evaluate>(&EvaluateArguments {
            expression: expression.to_owned(),
            frame_id: Some(frame),
            context: context.to_owned(),
        }))
        .unwrap_or_else(|error| panic!("{expression}: {error}"))
        .result
    }

    /// Asks the adapter to start the program again, and waits for its answer.
    pub fn restarts(&self) {
        let arguments = self.plan.arguments.clone();
        block_on(
            self.root
                .request::<Restart>(&RestartArguments { arguments }),
        )
        .expect("the program restarts");
    }

    /// Sets the variable `name` of `reference` to what `value` evaluates to.
    pub fn set(&self, reference: i64, name: &str, value: &str) -> String {
        self.try_set(reference, name, value)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    /// Tries to set the variable `name` of `reference`: the new value, or what the adapter said
    /// against it.
    pub fn try_set(&self, reference: i64, name: &str, value: &str) -> Result<String, String> {
        block_on(self.client().request::<SetVariable>(&SetVariableArguments {
            variables_reference: reference,
            name: name.to_owned(),
            value: value.to_owned(),
        }))
        .map(|body| body.value)
        .map_err(|error| error.to_string())
    }

    /// Sets the variable `name` of the scope `scope` of `frame` to `value`, and checks that the
    /// program holds it: an expression reads it. The variables of the scope are not read again,
    /// because js-debug gives the old value for them until the program moves, which is why the
    /// editor shows what `setVariable` answered.
    pub fn set_and_check(&self, frame: i64, scope: &str, name: &str, value: &str) {
        let reference = self.scope(frame, scope);
        assert_eq!(self.set(reference, name, value), value);
        assert_eq!(self.evaluate(frame, name, "repl"), value);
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
pub const SCENARIOS: [Scenario; 16] = [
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
        name: "jsdebug-session",
        plan: node_session_plan,
        drive: node_session,
    },
    Scenario {
        name: "jsdebug-typescript",
        plan: node_typescript_plan,
        drive: node_typescript,
    },
    Scenario {
        name: "jsdebug-pause",
        plan: node_pause_plan,
        drive: node_pause,
    },
    Scenario {
        name: "jsdebug-restart",
        plan: node_pause_plan,
        drive: node_restart,
    },
    Scenario {
        name: "jsdebug-terminal",
        plan: node_terminal_plan,
        drive: node_terminal,
    },
    Scenario {
        name: "codelldb-session",
        plan: rust_session_plan,
        drive: rust_session,
    },
    Scenario {
        name: "lldbdap-session",
        plan: lldb_dap_session_plan,
        drive: lldb_dap_session,
    },
    Scenario {
        name: "jsdebug-nodetest",
        plan: node_test_plan,
        drive: node_test,
    },
    Scenario {
        name: "deno-session",
        plan: deno_plan,
        drive: deno_session,
    },
    Scenario {
        name: "delve-session",
        plan: go_session_plan,
        drive: go_session,
    },
    Scenario {
        name: "delve-test",
        plan: go_test_plan,
        drive: go_test,
    },
    Scenario {
        name: "java-session",
        plan: java_demo_plan,
        drive: java_demo,
    },
    Scenario {
        name: "kotlin-session",
        plan: kotlin_greeter_plan,
        drive: kotlin_greeter,
    },
];

const MAIN_GO: &str = include_str!("../fixtures/go/main.go");
const RUNTIME_APP: &str = include_str!("../fixtures/runtime-app.ts");
const MATH_TEST_JS: &str = include_str!("../fixtures/math.test.js");
const DEMO_JAVA: &str = include_str!("../fixtures/Demo.java");
const GREETER_KT: &str = include_str!("../fixtures/Greeter.kt");

/// The line of `text` that holds `needle`, from one.
fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle}"))
        + 1
}

/// The arguments that launch the class `class` of Java or Kotlin, whose classes are in `entry`,
/// a folder or a jar of `work`.
fn jvm_arguments(work: &Path, class: &str, entry: &str) -> Value {
    json!({
        "name": class, "type": "java", "request": "launch", "mainClass": class,
        "classPaths": [work.join(entry)], "cwd": work, "projectRoot": work, "args": [],
        "env": {}, "stopOnEntry": false, "console": "internalConsole",
    })
}

/// `Demo`, a Java program with breakpoints in `main` and in the method it calls.
fn java_demo_plan(work: &Path) -> Plan {
    let source = work.join("Demo.java");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &source,
        Breakpoint::new(line_of(DEMO_JAVA, "total += square(i)")),
    );
    breakpoints.set(
        &source,
        Breakpoint {
            condition: Some("n == 2".to_owned()),
            ..Breakpoint::new(line_of(DEMO_JAVA, "int result"))
        },
    );
    breakpoints.set(
        &source,
        Breakpoint {
            log_message: Some("logged {i}".to_owned()),
            ..Breakpoint::new(line_of(DEMO_JAVA, "System.out.println(\"round"))
        },
    );
    plan("jvm", jvm_arguments(work, "Demo", "out"), breakpoints)
}

/// Stops, variables of every shape, expressions, a conditional breakpoint, a logpoint,
/// stepping, a change of a variable, and the exception that ends the program.
fn java_demo(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.name, "Demo.main");
    assert_eq!(top.line, line_of(DEMO_JAVA, "total += square(i)"));
    let locals = run.locals(top.id, "locals");
    assert_eq!(variable(&locals, "total").value, "0");
    assert_eq!(variable(&locals, "text").value, "\"hello\"");
    assert_eq!(variable(&locals, "color").value, "Color.GREEN");
    let numbers = run.children(variable(&locals, "numbers").variables_reference);
    assert_eq!(variable(&numbers, "[1]").value, "5");
    let list = variable(&locals, "list");
    assert!(list.value.ends_with("size = 3"), "{list:?}");
    assert_eq!(run.children(list.variables_reference)[2].value, "3");
    let ann = run.children(variable(&locals, "ann").variables_reference);
    assert_eq!(variable(&ann, "age").value, "30");
    // The three contexts an expression is read in.
    assert_eq!(run.evaluate(top.id, "list.size() * 2", "watch"), "6");
    assert_eq!(
        run.evaluate(top.id, "ann.name.toUpperCase()", "repl"),
        "\"ANN\""
    );
    assert_eq!(run.evaluate(top.id, "numbers[2]", "hover"), "6");
    run.set_and_check(top.id, "locals", "total", "100");

    // Into the call: its breakpoint's condition is false for the first two calls.
    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(
        (frames[0].name.as_str(), frames[1].name.as_str()),
        ("Demo.square", "Demo.main")
    );
    run.step::<Next>(thread);
    assert_eq!(
        variable(&run.locals(run.top(thread).id, "locals"), "result").value,
        "0"
    );
    run.step::<StepOut>(thread);
    assert_eq!(run.top(thread).name, "Demo.main");

    // The breakpoint of `square` waits for the call with 2; the loop's own stops first.
    for _ in 0..2 {
        run.go::<Continue>(thread);
        let stop = run.stops("breakpoint");
        assert_eq!(run.top(stop.thread_id.expect("a thread")).name, "Demo.main");
    }
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.name, "Demo.square");
    assert_eq!(variable(&run.locals(top.id, "locals"), "n").value, "2");

    // The loop ends, and the exception nobody catches stops the program.
    run.go::<Continue>(thread);
    let stop = run.stops("exception");
    let thread = stop.thread_id.expect("a thread");
    let info = block_on(
        run.client()
            .request::<ExceptionInfo>(&ThreadArguments { thread_id: thread }),
    )
    .expect("exception info");
    assert_eq!(info.exception_id, "java.lang.IllegalStateException");
    let message = info.details.and_then(|details| details.message);
    assert_eq!(message.as_deref(), Some("boom"));
    run.go::<Continue>(thread);
    run.terminates();
    let printed = run.output.replace("\r\n", "\n");
    assert!(printed.contains("logged 0"), "{printed}");
    assert!(printed.contains("round 2"), "{printed}");
    assert_eq!(run.exited, Some(1));
    run.end();
}

/// `GreeterKt`, a Kotlin program: breakpoints in a function, in a lambda and in `main`.
fn kotlin_greeter_plan(work: &Path) -> Plan {
    let source = work.join("Greeter.kt");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &source,
        Breakpoint::new(line_of(GREETER_KT, "sum += item.price")),
    );
    breakpoints.set(
        &source,
        Breakpoint::new(line_of(GREETER_KT, "val result = total")),
    );
    // The jar has the Kotlin runtime in it.
    plan(
        "jvm",
        jvm_arguments(work, "demo.GreeterKt", "out.jar"),
        breakpoints,
    )
}

/// Breakpoints bind in the `.kt` file, and the values are Kotlin's.
fn kotlin_greeter(mut run: Run, work: &Path) {
    let _ = work;
    // The call is on the line that stops first, in `main`.
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.name, "GreeterKt.main");
    assert_eq!(top.line, line_of(GREETER_KT, "val result = total"));
    assert!(top.source.as_ref().is_some_and(|source| {
        source
            .path
            .as_ref()
            .is_some_and(|path| is_file_named(path, "Greeter.kt"))
    }));
    let items = run.locals(top.id, "locals");
    assert_eq!(run.evaluate(top.id, "items.size()", "watch"), "2");
    assert!(
        variable(&items, "items").value.ends_with("size = 2"),
        "{items:?}"
    );

    // Then the loop of `total`, which reads each item.
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.name, "GreeterKt.total");
    assert_eq!(top.line, line_of(GREETER_KT, "sum += item.price"));
    let locals = run.locals(top.id, "locals");
    assert_eq!(variable(&locals, "sum").value, "0");
    assert!(
        variable(&locals, "item")
            .value
            .contains("Item(name=apple, price=3)")
    );
    assert_eq!(run.evaluate(top.id, "item.price * 2 + sum", "watch"), "6");
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(variable(&run.locals(top.id, "locals"), "sum").value, "3");
    run.step::<Next>(thread);
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("Hello, Kotlin"), "{}", run.output);
    assert!(run.output.contains("total = 8"), "{}", run.output);
    run.end();
}

/// The tests of Node's own runner, run as the Test Explorer debugs them: `node --test` with the
/// file, and no program of the entry's own. Node starts a process for the file, which js-debug
/// follows in a child session of its own; a breakpoint is in the first test.
fn node_test_plan(work: &Path) -> Plan {
    let file = work.join("math.test.js");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &file,
        Breakpoint::new(line_of(MATH_TEST_JS, "const sum = add(2, 3)")),
    );
    let entry = json!({
        "name": "Debug adds", "adapter": "js-debug", "cwd": work, "outputCapture": "std",
        "runtimeArgs": ["--test", "--test-reporter=spec", "--test-name-pattern=^adds$", "math.test.js"],
    });
    let config: LaunchConfig = serde_json::from_value(entry).expect("a configuration");
    let arguments = config.arguments(AdapterKind::JsDebug).expect("arguments");
    plan("js-debug", arguments, breakpoints)
}

/// The test stops in the child session of the file, where the values and the steps are those of
/// any program of Node, and ends with the report the spec reporter prints.
fn node_test(mut run: Run, work: &Path) {
    let _ = work;
    run.settles_with(1);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, line_of(MATH_TEST_JS, "const sum = add(2, 3)"));
    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(frames[0].name, "global.add");
    run.step::<StepOut>(thread);
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("adds"), "{}", run.output);
    assert!(!run.output.contains("subtracts"), "{}", run.output);
    run.end();
}

/// A program of Deno, which js-debug starts waiting for a debugger on a port of the inspector and
/// attaches to: a conditional breakpoint in the loop of `total`, and one at the call.
fn deno_plan(work: &Path) -> Plan {
    let app = work.join("runtime-app.ts");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &app,
        Breakpoint {
            condition: Some("item === 3".to_owned()),
            ..Breakpoint::new(line_of(RUNTIME_APP, "result += item"))
        },
    );
    breakpoints.set(
        &app,
        Breakpoint::new(line_of(RUNTIME_APP, "const sum = total(values)")),
    );
    Plan {
        exception_filters: Some(vec!["uncaught".to_owned()]),
        ..plan(
            "js-debug",
            node_arguments(
                &app,
                // The port of the inspector is named, which Vireo otherwise picks, so that
                // the recording of the session can be replayed.
                &json!({"runtime": "deno", "attachSimplePort": DENO_INSPECTOR_PORT,
                    "runtimeArgs": ["run", format!("--inspect-wait=127.0.0.1:{DENO_INSPECTOR_PORT}"), "--allow-all"]}),
            ),
            breakpoints,
        )
    }
}

/// Stops, variables, an expression, stepping out, and the output of the program, as a Node
/// program has them.
fn deno_session(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, line_of(RUNTIME_APP, "const sum = total(values)"));
    // The program is a module, whose variables are those of its own scope.
    let module = run.locals(top.id, "module");
    assert!(variable(&module, "values").value.contains("[1, 2, 3, 4]"));
    run.step::<StepIn>(thread);
    assert_eq!(run.top(thread).name, "total");
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, line_of(RUNTIME_APP, "result += item"));
    let locals = run.locals(top.id, "local");
    assert_eq!(variable(&locals, "result").value, "3");
    // The loop's own variable is of the scope of its block.
    assert_eq!(run.evaluate(top.id, "item", "watch"), "3");
    assert_eq!(run.evaluate(top.id, "result + item", "repl"), "6");
    // Stepping out ends in the caller, at the line the call is on or the one after it.
    run.step::<StepOut>(thread);
    let call = line_of(RUNTIME_APP, "const sum = total(values)");
    let top = run.top(thread);
    assert!(top.name != "total" && top.line >= call, "{top:?}");
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("starting"), "{}", run.output);
    assert!(run.output.contains("sum 10"), "{}", run.output);
    run.end();
}

/// The arguments Delve starts the package in `work` with, `mode` being `debug` for the program
/// and `test` for its tests, which `args` choose among.
fn go_arguments(work: &Path, mode: &str, args: &[&str]) -> Value {
    let config = LaunchConfig {
        name: "demo".to_owned(),
        program: Some(work.display().to_string()),
        cwd: Some(work.display().to_string()),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        // The program is built into the folder, where the recording can name it.
        extra: serde_json::Map::from_iter([
            ("mode".to_owned(), json!(mode)),
            ("output".to_owned(), json!(work.join("demo-debug"))),
        ]),
        ..LaunchConfig::default()
    };
    config
        .arguments(AdapterKind::Delve)
        .expect("arguments for Delve")
}

/// A breakpoint in the loop of `main` that waits for the last round, one on the call of
/// `Area` (so that stepping in has somewhere to go), and a logpoint in the loop of `Area`.
fn go_session_plan(work: &Path) -> Plan {
    let source = work.join("main.go");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &source,
        Breakpoint {
            condition: Some("round == 2".to_owned()),
            ..Breakpoint::new(line_of(MAIN_GO, "counter += round"))
        },
    );
    breakpoints.set(
        &source,
        Breakpoint::new(line_of(MAIN_GO, "area := Area(shape)")),
    );
    breakpoints.set(
        &source,
        Breakpoint {
            log_message: Some("corner {i}".to_owned()),
            ..Breakpoint::new(line_of(MAIN_GO, "total += corner.X"))
        },
    );
    plan("delve", go_arguments(work, "debug", &[]), breakpoints)
}

/// A Go program: a conditional breakpoint, nested values, expressions, a logpoint, stepping
/// in and out, and the output the program prints.
fn go_session(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.name, "main.main");
    assert_eq!(top.line, line_of(MAIN_GO, "counter += round"));
    let locals = run.locals(top.id, "locals");
    assert_eq!(variable(&locals, "round").value, "2");
    assert_eq!(variable(&locals, "counter").value, "1");

    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, line_of(MAIN_GO, "area := Area(shape)"));
    let locals = run.locals(top.id, "locals");
    let shape = variable(&locals, "shape");
    assert!(shape.variables_reference > 0, "{shape:?}");
    let fields = run.children(shape.variables_reference);
    assert_eq!(variable(&fields, "Name").value, "\"square\"");
    let corners = run.children(variable(&fields, "Corners").variables_reference);
    assert_eq!(corners.len(), 4, "{corners:?}");
    let first = run.children(corners[1].variables_reference);
    assert_eq!(variable(&first, "X").value, "4");
    // The three contexts an expression is read in.
    assert_eq!(run.evaluate(top.id, "len(shape.Corners) + 1", "watch"), "5");
    assert_eq!(run.evaluate(top.id, "counter * 2", "repl"), "6");
    assert_eq!(run.evaluate(top.id, "shape.Name", "hover"), "\"square\"");
    run.set_and_check(top.id, "locals", "counter", "7");
    run.set_and_check(top.id, "locals", "counter", "3");

    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(
        (frames[0].name.as_str(), frames[1].name.as_str()),
        ("main.Area", "main.main")
    );
    // The call stops at the function's first line, and a variable exists once it is declared.
    run.step::<Next>(thread);
    run.step::<Next>(thread);
    assert_eq!(
        variable(&run.locals(run.top(thread).id, "locals"), "total").value,
        "0"
    );
    run.step::<StepOut>(thread);
    assert_eq!(run.top(thread).name, "main.main");

    run.go::<Continue>(thread);
    run.terminates();
    let printed = run.output.replace("\r\n", "\n");
    assert!(printed.contains("starting"), "{printed}");
    assert!(printed.contains("square area 16 counter 3"), "{printed}");
    assert!(printed.contains("corner 0"), "{printed}");
    run.end();
}

/// `TestArea`, run by Delve as `go test` would, with a breakpoint in the function it tests.
fn go_test_plan(work: &Path) -> Plan {
    let source = work.join("main.go");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(
        &source,
        Breakpoint::new(line_of(MAIN_GO, "return total / 2")),
    );
    plan(
        "delve",
        go_arguments(work, "test", &["-test.v", "-test.run", "^TestArea$"]),
        breakpoints,
    )
}

/// The test stops in the code it tests, and its own verdict is in the output.
fn go_test(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let frames = run.frames(thread);
    assert_eq!(frames[0].name, "demo.Area");
    assert_eq!(frames[1].name, "demo.TestArea");
    let locals = run.locals(frames[0].id, "locals");
    assert_eq!(variable(&locals, "total").value, "8");
    run.go::<Continue>(thread);
    run.terminates();
    let printed = run.output.replace("\r\n", "\n");
    assert!(printed.contains("--- PASS: TestArea"), "{printed}");
    assert!(!printed.contains("TestOther"), "{printed}");
    assert_eq!(run.exited, Some(0));
    run.end();
}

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
    // A number is changed and changed back, and the scope reads what it was changed to.
    run.set_and_check(top.id, "locals", "result", "111");
    run.set_and_check(top.id, "locals", "result", "3");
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
        run.client()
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
    native_plan(work, "codelldb")
}

fn lldb_dap_session_plan(work: &Path) -> Plan {
    native_plan(work, "lldb-dap")
}

/// The Rust program of `work` under the LLDB adapter `adapter`.
fn native_plan(work: &Path, adapter: &str) -> Plan {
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
        "console": "internalConsole",
    });
    plan(adapter, arguments, breakpoints)
}

/// A native program: a conditional breakpoint, nested values, stepping and the program's own
/// output, which `CodeLLDB` does not send as events.
fn rust_session(run: Run, work: &Path) {
    let _ = work;
    native_session(run, true);
}

/// The same under `lldb-dap`, which has no formatters for Rust: a `String` is its fields.
fn lldb_dap_session(run: Run, work: &Path) {
    let _ = work;
    native_session(run, false);
}

/// The native session; `formatted` when the adapter shows Rust values as Rust does.
fn native_session(mut run: Run, formatted: bool) {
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
    let name = variable(&fields, "name");
    if formatted {
        assert_eq!(name.value.trim_matches('"'), "square");
        let corners = run.children(variable(&fields, "corners").variables_reference);
        assert!(corners.len() >= 4, "{corners:?}");
    } else {
        assert!(name.variables_reference > 0, "{name:?}");
    }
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

/// The arguments js-debug starts `program` with, made the way a launch file entry is.
fn node_arguments(program: &Path, extra: &Value) -> Value {
    let mut entry = json!({
        "name": "app", "adapter": "js-debug", "program": program, "cwd": program.parent(),
    });
    entry
        .as_object_mut()
        .expect("an object")
        .extend(extra.as_object().expect("an object").clone());
    let config: LaunchConfig = serde_json::from_value(entry).expect("a configuration");
    config.arguments(AdapterKind::JsDebug).expect("arguments")
}

/// Breakpoints on the line that calls `total`, on its loop under a condition, and a logpoint
/// on the first loop; and the exceptions nobody catches, which js-debug does not stop on
/// unless it is told to.
fn node_session_plan(work: &Path) -> Plan {
    let app = work.join("app.js");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&app, Breakpoint::new(23));
    breakpoints.set(
        &app,
        Breakpoint {
            condition: Some("item === 3".to_owned()),
            ..Breakpoint::new(11)
        },
    );
    breakpoints.set(
        &app,
        Breakpoint {
            log_message: Some("loop {i}".to_owned()),
            ..Breakpoint::new(21)
        },
    );
    Plan {
        exception_filters: Some(vec!["uncaught".to_owned()]),
        ..plan("js-debug", node_arguments(&app, &json!({})), breakpoints)
    }
}

/// A program of Node, which runs in a child session of the one the adapter began with: the
/// breakpoints, stepping, variables, the console and the exception are those of the child.
fn node_session(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let threads = run.threads();
    assert!(
        threads.len() == 1 && threads[0].name.starts_with("app.js"),
        "{threads:?}"
    );
    let top = run.top(thread);
    assert_eq!((top.line, top.name.as_str()), (23, "global.main"));
    // Variables, and the nested ones of an object that holds a list of objects.
    let locals = run.locals(top.id, "local");
    let values = variable(&locals, "values");
    assert_eq!(values.value, "(4) [1, 2, 3, 4]");
    let data = variable(&locals, "data");
    assert!(data.variables_reference > 0);
    let fields = run.children(data.variables_reference);
    let points = run.children(variable(&fields, "points").variables_reference);
    let point = run.children(variable(&points, "0").variables_reference);
    assert_eq!(variable(&point, "x").value, "1");
    // The three contexts an expression is read in.
    assert_eq!(run.evaluate(top.id, "values.length + 1", "watch"), "5");
    assert_eq!(run.evaluate(top.id, "values[1]", "repl"), "2");
    assert_eq!(run.evaluate(top.id, "values", "hover"), "(4) [1, 2, 3, 4]");
    // A variable is changed, and what the program does with it follows.
    assert_eq!(run.set(values.variables_reference, "0", "9"), "9");
    assert_eq!(run.evaluate(top.id, "values[0]", "repl"), "9");
    // An expression that fails is refused, and the adapter says why.
    let scope = run.scope(top.id, "local");
    let refused = run
        .try_set(scope, "values", "nothing_by_this_name")
        .expect_err("an expression that fails");
    assert!(refused.contains("nothing_by_this_name"), "{refused}");

    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(
        (frames[0].name.as_str(), frames[1].name.as_str()),
        ("global.total", "global.main")
    );
    run.step::<Next>(thread);
    assert_eq!(run.top(thread).line, 10);

    // The conditional breakpoint skips the items before the one it names.
    run.go::<Continue>(thread);
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, 11);
    assert_eq!(variable(&run.locals(top.id, "local"), "result").value, "11");
    // A number is changed and changed back, and the scope reads what it was changed to.
    run.set_and_check(top.id, "local", "result", "111");
    run.set_and_check(top.id, "local", "result", "11");
    run.step::<StepOut>(thread);
    assert_eq!(run.top(thread).name, "global.main");
    // The logpoint printed instead of stopping, and so did the program.
    assert!(run.output.contains("loop 0"), "{}", run.output);
    assert!(run.output.contains("starting"));

    // The program ends with an error nobody catches, which stops it.
    run.go::<Continue>(thread);
    let stop = run.stops("exception");
    let thread = stop.thread_id.expect("a thread");
    let info = block_on(
        run.client()
            .request::<ExceptionInfo>(&ThreadArguments { thread_id: thread }),
    )
    .expect("exception info");
    assert_eq!(info.exception_id, "Error: boom");
    let trace = info.details.and_then(|details| details.stack_trace);
    assert!(trace.is_some_and(|trace| trace.contains("app.js")));
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("sum 18"), "{}", run.output);
    assert!(run.output.contains("Process exited with code 1"));
    run.end();
}

/// A TypeScript program, which Node runs as it is by stripping the types: no build, no source
/// map, and the breakpoint is in the `.ts` file.
fn node_typescript_plan(work: &Path) -> Plan {
    let app = work.join("app.ts");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&app, Breakpoint::new(17));
    plan("js-debug", node_arguments(&app, &json!({})), breakpoints)
}

/// Whether `path` names a file called `name`. A recording made on Windows has `\` in its paths,
/// which `Path::ends_with` does not take for a separator on any other system.
fn is_file_named(path: &Path, name: &str) -> bool {
    path.to_string_lossy().ends_with(name)
}

fn node_typescript(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!((top.line, top.name.as_str()), (17, "global.main"));
    let source = top
        .source
        .as_ref()
        .and_then(|source| source.path.as_deref());
    assert!(
        source.is_some_and(|path| is_file_named(path, "app.ts")),
        "{top:?}"
    );
    let locals = run.locals(top.id, "local");
    assert_eq!(variable(&locals, "values").value, "(4) [1, 2, 3, 4]");
    // Stepping goes through the typed function line by line, in the `.ts` file.
    run.step::<StepIn>(thread);
    let frames = run.frames(thread);
    assert_eq!(
        (frames[0].name.as_str(), frames[1].name.as_str()),
        ("global.total", "global.main")
    );
    run.step::<Next>(thread);
    assert_eq!(run.top(thread).line, 8);
    run.go::<Continue>(thread);
    run.terminates();
    assert!(run.output.contains("sum 10 1"), "{}", run.output);
    run.end();
}

fn node_pause_plan(work: &Path) -> Plan {
    plan(
        "js-debug",
        node_arguments(&work.join("spin.js"), &json!({})),
        Breakpoints::default(),
    )
}

/// A program that never stops by itself, stopped from outside.
fn node_pause(mut run: Run, work: &Path) {
    let _ = work;
    run.settles_with(1);
    std::thread::sleep(Duration::from_millis(500));
    let threads = run.threads();
    run.go::<Pause>(threads[0].id);
    let stop = run.stops("pause");
    let top = run.top(stop.thread_id.expect("a thread"));
    assert!(top.source.is_some() && top.line > 0, "{top:?}");
    run.end();
}

/// The adapter starts the program over, in a new session of its own, and the old one ends.
fn node_restart(mut run: Run, work: &Path) {
    let _ = work;
    run.settles_with(1);
    assert!(run.root.capabilities().supports_restart_request);
    run.restarts();
    run.settles_with(2);
    std::thread::sleep(Duration::from_millis(500));
    let threads = run.threads();
    run.go::<Pause>(threads[0].id);
    run.stops("pause");
    run.end();
}

/// The program is run by the editor, in a terminal, as the adapter asks.
fn node_terminal_plan(work: &Path) -> Plan {
    let app = work.join("app.js");
    let mut breakpoints = Breakpoints::default();
    breakpoints.set(&app, Breakpoint::new(23));
    plan(
        "js-debug",
        node_arguments(&app, &json!({"console": "integratedTerminal"})),
        breakpoints,
    )
}

fn node_terminal(mut run: Run, work: &Path) {
    let _ = work;
    let stop = run.stops("breakpoint");
    let thread = stop.thread_id.expect("a thread");
    let top = run.top(thread);
    assert_eq!(top.line, 23);
    let locals = run.locals(top.id, "local");
    assert_eq!(variable(&locals, "values").value, "(4) [1, 2, 3, 4]");
    run.go::<Continue>(thread);
    run.terminates();
    run.end();
}

/// The port a Node program that is attached to listens for the inspector on.
pub const INSPECTOR_PORT: u16 = 9333;

/// Where the inspector of the Deno program of the scenario listens.
const DENO_INSPECTOR_PORT: u16 = 9334;

/// Attaches to a Node program that listens for the inspector, and pauses it. The program is
/// started by the caller.
pub fn node_attach_and_pause(connected: (Client, Events), work: &Path, options: Options) -> Run {
    let arguments = node_arguments(
        &work.join("spin.js"),
        &json!({"request": "attach", "port": INSPECTOR_PORT}),
    );
    let attach = Plan {
        attach: true,
        ..plan("js-debug", arguments, Breakpoints::default())
    };
    let mut run = Run::begin_with(connected, attach, options);
    run.settles_with(1);
    std::thread::sleep(Duration::from_millis(300));
    let threads = run.threads();
    run.go::<Pause>(threads[0].id);
    run.stops("pause");
    run
}
