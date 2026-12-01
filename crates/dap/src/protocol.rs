//! The messages of the Debug Adapter Protocol that Vireo speaks.
//!
//! Each request is a type that implements [`Request`], which ties its command name to the
//! types of its arguments and of the body of its answer, so a call is checked by the compiler.
//! Fields the adapter may leave out are optional, and unknown fields are ignored: adapters
//! add their own.

use std::path::PathBuf;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::Reverse;

/// A request the editor can make of an adapter.
pub trait Request {
    /// The name of the command on the wire.
    const COMMAND: &'static str;
    /// What the request carries.
    type Arguments: Serialize;
    /// What the answer carries.
    type Body: DeserializeOwned;
}

/// Declares the request `$name` whose command is `$command`.
macro_rules! request {
    ($(#[$doc:meta])* $name:ident, $command:literal, $arguments:ty, $body:ty) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy)]
        pub enum $name {}

        impl Request for $name {
            const COMMAND: &'static str = $command;
            type Arguments = $arguments;
            type Body = $body;
        }
    };
}

/// The body of an answer that says nothing; whatever it holds is ignored.
pub type NoBody = IgnoredAny;

/// A file, as the adapter names it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// A short name, such as the file's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Where the file is on the machine of the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// Positive for a source that is not a file, whose text is asked of the adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_reference: Option<i64>,
}

impl Source {
    /// The source of the file at `path`.
    pub fn file(path: PathBuf) -> Self {
        Self {
            name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            path: Some(path),
            source_reference: None,
        }
    }
}

/// What the adapter can do, which it says when it is initialized. Only the parts Vireo acts on
/// are read.
#[expect(clippy::struct_excessive_bools, reason = "the protocol's own flags")]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Capabilities {
    /// Whether the editor has to say, with `configurationDone`, that it is done setting up.
    pub supports_configuration_done_request: bool,
    /// Whether breakpoints may have a condition.
    pub supports_conditional_breakpoints: bool,
    /// Whether breakpoints may have a hit count condition.
    pub supports_hit_conditional_breakpoints: bool,
    /// Whether breakpoints may log a message instead of stopping.
    pub supports_log_points: bool,
    /// Whether a request in flight can be cancelled.
    pub supports_cancel_request: bool,
    /// Whether the adapter ends the debuggee on `terminate`, apart from `disconnect`.
    pub supports_terminate_request: bool,
    /// Whether `evaluate` may be asked for a hover.
    pub supports_evaluate_for_hovers: bool,
    /// Whether the adapter can restart the session by itself.
    pub supports_restart_request: bool,
    /// Whether the value of a variable can be changed.
    pub supports_set_variable: bool,
    /// Whether the adapter can say what an exception is, when the program stops on one.
    pub supports_exception_info_request: bool,
    /// The kinds of exceptions the program can be made to stop on.
    pub exception_breakpoint_filters: Vec<ExceptionFilter>,
}

impl Capabilities {
    /// What is known once the adapter has reported `update`, which names only what changed.
    #[must_use]
    pub fn updated(&self, update: &Value) -> Self {
        let mut known = serde_json::to_value(self).unwrap_or(Value::Null);
        if let (Some(known), Some(update)) = (known.as_object_mut(), update.as_object()) {
            known.extend(
                update
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone())),
            );
        }
        serde_json::from_value(known).unwrap_or_else(|_| self.clone())
    }
}

/// A kind of exception the program can stop on, such as the ones nobody catches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExceptionFilter {
    /// What `setExceptionBreakpoints` calls it.
    pub filter: String,
    /// What people call it.
    pub label: String,
    /// A longer explanation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether it is on unless the editor says otherwise.
    #[serde(default)]
    pub default: bool,
}

/// What the editor tells the adapter about itself when it starts.
#[expect(clippy::struct_excessive_bools, reason = "the protocol's own flags")]
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeArguments {
    /// Identifies the editor.
    #[serde(rename = "clientID")]
    pub client_id: String,
    /// Names the editor for people.
    pub client_name: String,
    /// Identifies the adapter, as the editor knows it.
    #[serde(rename = "adapterID")]
    pub adapter_id: String,
    /// Whether lines are numbered from one.
    pub lines_start_at1: bool,
    /// Whether columns are numbered from one.
    pub columns_start_at1: bool,
    /// How paths are written: `path` or `uri`.
    pub path_format: String,
    /// The editor shows the type of each variable.
    pub supports_variable_type: bool,
    /// The editor does not page long lists of variables.
    pub supports_variable_paging: bool,
    /// The editor opens the sessions an adapter asks for with `startDebugging`.
    pub supports_start_debugging_request: bool,
    /// The editor runs the programs an adapter asks for with `runInTerminal`.
    pub supports_run_in_terminal_request: bool,
}

impl InitializeArguments {
    /// The arguments Vireo sends to the adapter `adapter_id`.
    pub fn new(adapter_id: &str) -> Self {
        Self {
            client_id: "vireo".to_owned(),
            client_name: "Vireo".to_owned(),
            adapter_id: adapter_id.to_owned(),
            lines_start_at1: true,
            columns_start_at1: true,
            path_format: "path".to_owned(),
            supports_variable_type: true,
            supports_variable_paging: false,
            supports_start_debugging_request: true,
            supports_run_in_terminal_request: true,
        }
    }
}

/// A breakpoint as the editor asks for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceBreakpoint {
    /// The line, from one.
    pub line: usize,
    /// An expression that has to be true for the breakpoint to stop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// How many hits it takes to stop, as the adapter reads it (`>5`, `3`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hit_condition: Option<String>,
    /// A message to log, with `{expressions}`, in place of stopping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_message: Option<String>,
}

/// A breakpoint as the adapter reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Breakpoint {
    /// Identifies the breakpoint in `breakpoint` events and in what stops.
    #[serde(default)]
    pub id: Option<i64>,
    /// Whether the adapter placed it.
    #[serde(default)]
    pub verified: bool,
    /// Says why it could not be placed.
    #[serde(default)]
    pub message: Option<String>,
    /// The line it ended up on, which may not be the one asked for.
    #[serde(default)]
    pub line: Option<usize>,
    /// The file, when the adapter says.
    #[serde(default)]
    pub source: Option<Source>,
}

request!(
    /// Starts the conversation, and learns what the adapter can do.
    Initialize,
    "initialize",
    InitializeArguments,
    Capabilities
);

request!(
    /// Starts the program under the debugger. The arguments are the adapter's own.
    Launch,
    "launch",
    Value,
    NoBody
);

request!(
    /// Attaches to a program that runs already. The arguments are the adapter's own.
    Attach,
    "attach",
    Value,
    NoBody
);

request!(
    /// Says the editor has sent its breakpoints and the program may run.
    ConfigurationDone,
    "configurationDone",
    Option<Value>,
    NoBody
);

/// The breakpoints of one file.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetBreakpointsArguments {
    /// The file.
    pub source: Source,
    /// All its breakpoints; those not listed are removed.
    pub breakpoints: Vec<SourceBreakpoint>,
}

/// What the adapter made of the breakpoints, in the order they were listed.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SetBreakpointsBody {
    /// One for each breakpoint asked for.
    #[serde(default)]
    pub breakpoints: Vec<Breakpoint>,
}

request!(
    /// Replaces the breakpoints of a file.
    SetBreakpoints,
    "setBreakpoints",
    SetBreakpointsArguments,
    SetBreakpointsBody
);

/// The kinds of exceptions the program stops on.
#[derive(Debug, Clone, Serialize)]
pub struct SetExceptionBreakpointsArguments {
    /// The `filter` of each kind that is on.
    pub filters: Vec<String>,
}

request!(
    /// Replaces the kinds of exceptions the program stops on.
    SetExceptionBreakpoints,
    "setExceptionBreakpoints",
    SetExceptionBreakpointsArguments,
    NoBody
);

/// What an exception is, as the adapter tells it once the program stopped on it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionInfoBody {
    /// The kind of exception, such as its class.
    #[serde(default)]
    pub exception_id: String,
    /// What it says, for people.
    #[serde(default)]
    pub description: Option<String>,
    /// More: the message and where it was raised.
    #[serde(default)]
    pub details: Option<ExceptionDetails>,
}

/// The parts of an exception.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExceptionDetails {
    /// What the exception says.
    #[serde(default)]
    pub message: Option<String>,
    /// Its class.
    #[serde(default)]
    pub type_name: Option<String>,
    /// Where it was raised, as the language prints it.
    #[serde(default)]
    pub stack_trace: Option<String>,
}

request!(
    /// Says what the exception the thread stopped on is.
    ExceptionInfo,
    "exceptionInfo",
    ThreadArguments,
    ExceptionInfoBody
);

/// A thread of the program.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Thread {
    /// Identifies the thread.
    pub id: i64,
    /// Names it.
    pub name: String,
}

/// The threads of the program.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ThreadsBody {
    /// All of them.
    #[serde(default)]
    pub threads: Vec<Thread>,
}

request!(
    /// Lists the threads.
    Threads,
    "threads",
    Option<Value>,
    ThreadsBody
);

/// One frame of a call stack.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackFrame {
    /// Identifies the frame, for its scopes and for `evaluate`.
    pub id: i64,
    /// The function.
    pub name: String,
    /// The file, when the code has one.
    #[serde(default)]
    pub source: Option<Source>,
    /// The line, from one.
    #[serde(default)]
    pub line: usize,
    /// The column, from one.
    #[serde(default)]
    pub column: usize,
    /// How to show it: `subtle` for frames of libraries, `label` for separators.
    #[serde(default)]
    pub presentation_hint: Option<String>,
}

/// The arguments of `stackTrace`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTraceArguments {
    /// The thread.
    pub thread_id: i64,
    /// How many frames to skip.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_frame: Option<usize>,
    /// How many to give, at most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<usize>,
}

/// The call stack of a thread.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackTraceBody {
    /// The frames, the innermost first.
    #[serde(default)]
    pub stack_frames: Vec<StackFrame>,
    /// How many there are in all, when the adapter says.
    #[serde(default)]
    pub total_frames: Option<usize>,
}

request!(
    /// Gives the call stack of a stopped thread.
    StackTrace,
    "stackTrace",
    StackTraceArguments,
    StackTraceBody
);

/// A group of variables of a frame, such as its locals.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Scope {
    /// What the group is called.
    pub name: String,
    /// Asks for its variables.
    pub variables_reference: i64,
    /// Whether reading it is slow, so it is read on demand.
    #[serde(default)]
    pub expensive: bool,
}

/// The arguments of `scopes`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopesArguments {
    /// The frame.
    pub frame_id: i64,
}

/// The scopes of a frame.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ScopesBody {
    /// All of them.
    #[serde(default)]
    pub scopes: Vec<Scope>,
}

request!(
    /// Gives the scopes of a frame.
    Scopes,
    "scopes",
    ScopesArguments,
    ScopesBody
);

/// A variable, or a field of one.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    /// What it is called.
    pub name: String,
    /// Its value, as text.
    pub value: String,
    /// Its type, as text.
    #[serde(default, rename = "type")]
    pub type_name: Option<String>,
    /// Positive when it has children, which this asks for.
    #[serde(default)]
    pub variables_reference: i64,
    /// An expression that gives it, to watch or to set.
    #[serde(default)]
    pub evaluate_name: Option<String>,
}

/// The arguments of `variables`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariablesArguments {
    /// Which variables.
    pub variables_reference: i64,
}

/// The children of a scope or of a variable.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VariablesBody {
    /// All of them.
    #[serde(default)]
    pub variables: Vec<Variable>,
}

request!(
    /// Gives the variables of a scope or the children of a variable.
    Variables,
    "variables",
    VariablesArguments,
    VariablesBody
);

/// The arguments of the requests that move a thread: `continue`, `next`, `stepIn`, `stepOut`
/// and `pause`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadArguments {
    /// The thread.
    pub thread_id: i64,
}

request!(
    /// Lets the program run.
    Continue,
    "continue",
    ThreadArguments,
    NoBody
);
request!(
    /// Runs to the next line, without entering calls.
    Next,
    "next",
    ThreadArguments,
    NoBody
);
request!(
    /// Runs to the next line, entering calls.
    StepIn,
    "stepIn",
    ThreadArguments,
    NoBody
);
request!(
    /// Runs until the function returns.
    StepOut,
    "stepOut",
    ThreadArguments,
    NoBody
);
request!(
    /// Stops the program where it is.
    Pause,
    "pause",
    ThreadArguments,
    NoBody
);

/// The arguments of `evaluate`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluateArguments {
    /// The expression.
    pub expression: String,
    /// The frame to read it in; the global scope when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame_id: Option<i64>,
    /// Why: `watch`, `repl` or `hover`.
    pub context: String,
}

/// The value of an expression.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvaluateBody {
    /// The value, as text.
    pub result: String,
    /// Its type.
    #[serde(default, rename = "type")]
    pub type_name: Option<String>,
    /// Positive when it has children.
    #[serde(default)]
    pub variables_reference: i64,
}

request!(
    /// Reads the value of an expression in a frame.
    Evaluate,
    "evaluate",
    EvaluateArguments,
    EvaluateBody
);

/// The arguments of `setVariable`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SetVariableArguments {
    /// The scope or variable that holds the one to change.
    pub variables_reference: i64,
    /// Its name.
    pub name: String,
    /// What it becomes, as an expression the program evaluates.
    pub value: String,
}

/// The variable as it is after it was set.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetVariableBody {
    /// The new value, as text.
    pub value: String,
    /// Its type.
    #[serde(default, rename = "type")]
    pub type_name: Option<String>,
    /// Positive when it has children, which are not the ones it had.
    #[serde(default)]
    pub variables_reference: i64,
}

request!(
    /// Changes the value of a variable.
    SetVariable,
    "setVariable",
    SetVariableArguments,
    SetVariableBody
);

/// The arguments of `disconnect`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisconnectArguments {
    /// Whether the program ends with the session; for one the adapter started it does by
    /// default.
    pub terminate_debuggee: bool,
}

request!(
    /// Ends the session.
    Disconnect,
    "disconnect",
    DisconnectArguments,
    NoBody
);
request!(
    /// Asks the program to end, politely.
    Terminate,
    "terminate",
    Option<Value>,
    NoBody
);
/// The arguments of `restart`.
#[derive(Debug, Clone, Serialize)]
pub struct RestartArguments {
    /// The `launch` or `attach` arguments the session began with, which some adapters need to
    /// start the program again.
    pub arguments: Value,
}

request!(
    /// Starts the program again, in the same session.
    Restart,
    "restart",
    RestartArguments,
    NoBody
);

/// The arguments of `cancel`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelArguments {
    /// The request that is no longer wanted.
    pub request_id: i64,
}

request!(
    /// Tells the adapter an answer is no longer wanted.
    Cancel,
    "cancel",
    CancelArguments,
    NoBody
);

/// Why a thread stopped, and which.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoppedEvent {
    /// `breakpoint`, `step`, `pause`, `exception`, `entry` and others.
    pub reason: String,
    /// A longer explanation, for people.
    #[serde(default)]
    pub description: Option<String>,
    /// The thread, when it is one.
    #[serde(default)]
    pub thread_id: Option<i64>,
    /// Whether every thread stopped.
    #[serde(default)]
    pub all_threads_stopped: bool,
    /// More about the reason, such as the message of an exception.
    #[serde(default)]
    pub text: Option<String>,
    /// The breakpoints that were hit.
    #[serde(default)]
    pub hit_breakpoint_ids: Vec<i64>,
}

/// A thread went on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuedEvent {
    /// The thread.
    pub thread_id: i64,
    /// Whether all of them did.
    #[serde(default = "yes")]
    pub all_threads_continued: bool,
}

fn yes() -> bool {
    true
}

/// Text the program or the adapter printed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputEvent {
    /// `console`, `stdout`, `stderr`, `important` or `telemetry`; `console` when absent.
    #[serde(default)]
    pub category: Option<String>,
    /// The text.
    pub output: String,
    /// The file the text refers to.
    #[serde(default)]
    pub source: Option<Source>,
    /// The line it refers to.
    #[serde(default)]
    pub line: Option<usize>,
}

/// Something a breakpoint went through: the adapter placed, moved or removed it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BreakpointEvent {
    /// `changed`, `new` or `removed`.
    pub reason: String,
    /// The breakpoint.
    pub breakpoint: Breakpoint,
}

/// A thread started or ended.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEvent {
    /// `started` or `exited`.
    pub reason: String,
    /// The thread.
    pub thread_id: i64,
}

/// What an adapter asks for when `startDebugging` says another session has to begin: a
/// program it started has children of its own, or a debug target of its own, each of which is
/// debugged through a connection of its own.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct StartDebuggingArguments {
    /// `launch` or `attach`: which request the new session begins with.
    pub request: String,
    /// The arguments of that request, as the adapter wants them.
    #[serde(default)]
    pub configuration: Value,
}

impl StartDebuggingArguments {
    /// Whether the new session attaches rather than launches.
    pub fn attach(&self) -> bool {
        self.request == "attach"
    }

    /// What the session is called, when the configuration says.
    pub fn name(&self) -> Option<&str> {
        self.configuration.get("name").and_then(Value::as_str)
    }
}

/// What an adapter asks for when `runInTerminal` says the program is for the editor to run.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInTerminalArguments {
    /// `integrated` or `external`: where the editor is asked to run it.
    #[serde(default)]
    pub kind: Option<String>,
    /// What the terminal is called.
    #[serde(default)]
    pub title: Option<String>,
    /// The folder it runs in.
    #[serde(default)]
    pub cwd: String,
    /// The program and its arguments, one word each.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables to set, or with `null` to take away.
    #[serde(default)]
    pub env: Option<serde_json::Map<String, Value>>,
}

/// What the adapter reports on its own initiative.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The adapter is ready for breakpoints.
    Initialized,
    /// The program stopped.
    Stopped(StoppedEvent),
    /// The program went on.
    Continued(ContinuedEvent),
    /// The program or the adapter printed something.
    Output(OutputEvent),
    /// The program ended with `exit_code`, when it is known.
    Exited(Option<i64>),
    /// The session is over.
    Terminated,
    /// A breakpoint changed.
    Breakpoint(BreakpointEvent),
    /// A thread started or ended.
    Thread(ThreadEvent),
    /// The adapter can do more, or less, than it said: only what changed is in the update.
    Capabilities(Value),
    /// The adapter asks for another session, which the editor answers.
    StartDebugging(Reverse<StartDebuggingArguments>),
    /// The adapter asks for a program to be run in a terminal, which the editor answers.
    RunInTerminal(Reverse<RunInTerminalArguments>),
    /// An event Vireo has no use of its own for, which a client that was asked to forward them
    /// passes on as it came.
    Custom {
        /// The name of the event.
        name: String,
        /// What it carries.
        body: Value,
    },
    /// The adapter process is gone; nothing more comes.
    AdapterExited {
        /// Its exit code, when it ended by itself.
        status: Option<i32>,
        /// The last lines it wrote to its error output, which often say why it stopped.
        stderr: Option<String>,
    },
}

impl Event {
    /// Reads the event `name` with `body`; `None` for those Vireo does not use.
    pub fn parse(name: &str, body: Value) -> Option<Self> {
        fn read<T: DeserializeOwned>(name: &str, value: Value) -> Option<T> {
            serde_json::from_value(value)
                .map_err(|error| tracing::warn!(%error, event = name, "malformed dap event"))
                .ok()
        }
        Some(match name {
            "initialized" => Self::Initialized,
            "stopped" => Self::Stopped(read(name, body)?),
            "continued" => Self::Continued(read(name, body)?),
            "output" => Self::Output(read(name, body)?),
            "exited" => Self::Exited(body.get("exitCode").and_then(Value::as_i64)),
            "terminated" => Self::Terminated,
            "breakpoint" => Self::Breakpoint(read(name, body)?),
            "thread" => Self::Thread(read(name, body)?),
            "capabilities" => Self::Capabilities(body.get("capabilities")?.clone()),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_stopped_event_reads_the_fields_adapters_send() {
        let event = Event::parse(
            "stopped",
            json!({"reason": "breakpoint", "threadId": 7, "allThreadsStopped": true,
                   "hitBreakpointIds": [3], "preserveFocusHint": false}),
        );

        assert_eq!(
            event,
            Some(Event::Stopped(StoppedEvent {
                reason: "breakpoint".to_owned(),
                description: None,
                thread_id: Some(7),
                all_threads_stopped: true,
                text: None,
                hit_breakpoint_ids: vec![3],
            }))
        );
    }

    #[test]
    fn events_without_a_body_and_unknown_ones_are_handled() {
        assert_eq!(
            Event::parse("initialized", Value::Null),
            Some(Event::Initialized)
        );
        assert_eq!(
            Event::parse("terminated", Value::Null),
            Some(Event::Terminated)
        );
        assert_eq!(
            Event::parse("exited", json!({"exitCode": 3})),
            Some(Event::Exited(Some(3)))
        );
        assert_eq!(Event::parse("process", json!({"name": "x"})), None);
        assert_eq!(Event::parse("stopped", json!({"nonsense": 1})), None);
    }

    #[test]
    fn a_breakpoint_is_sent_without_what_it_does_not_have() {
        let line = SourceBreakpoint {
            line: 12,
            ..SourceBreakpoint::default()
        };
        assert_eq!(
            serde_json::to_value(&line).unwrap_or_default(),
            json!({"line": 12})
        );
        let conditional = SourceBreakpoint {
            line: 3,
            condition: Some("i > 2".to_owned()),
            hit_condition: Some(">5".to_owned()),
            log_message: None,
        };
        assert_eq!(
            serde_json::to_value(&conditional).unwrap_or_default(),
            json!({"line": 3, "condition": "i > 2", "hitCondition": ">5"})
        );
    }

    #[test]
    fn a_capabilities_event_changes_only_what_it_names() {
        let known = Capabilities {
            supports_conditional_breakpoints: true,
            exception_breakpoint_filters: vec![ExceptionFilter {
                filter: "cpp_throw".to_owned(),
                label: "C++: on throw".to_owned(),
                description: None,
                default: true,
            }],
            ..Capabilities::default()
        };
        let event = Event::parse(
            "capabilities",
            json!({"capabilities": {"exceptionBreakpointFilters": [
                {"filter": "rust_panic", "label": "Rust: on panic", "default": true}]}}),
        );
        let Some(Event::Capabilities(update)) = event else {
            panic!("a capabilities event");
        };

        let now = known.updated(&update);

        assert!(now.supports_conditional_breakpoints);
        assert_eq!(now.exception_breakpoint_filters.len(), 1);
        assert_eq!(now.exception_breakpoint_filters[0].filter, "rust_panic");
    }

    #[test]
    fn initialize_names_the_editor_and_counts_from_one() {
        let value = serde_json::to_value(InitializeArguments::new("lldb")).unwrap_or_default();

        assert_eq!(value["clientID"], "vireo");
        assert_eq!(value["adapterID"], "lldb");
        assert_eq!(value["linesStartAt1"], true);
        // The editor opens the sessions an adapter asks for, and runs the programs it names.
        assert_eq!(value["supportsStartDebuggingRequest"], true);
        assert_eq!(value["supportsRunInTerminalRequest"], true);
    }

    #[test]
    fn what_an_adapter_asks_the_editor_to_start_is_read_with_what_it_leaves_out() {
        let session: StartDebuggingArguments = serde_json::from_value(json!({
            "request": "attach",
            "configuration": {"name": "app.js [42]", "__pendingTargetId": "x"},
        }))
        .expect("a session");
        assert!(session.attach());
        assert_eq!(session.name(), Some("app.js [42]"));

        let terminal: RunInTerminalArguments = serde_json::from_value(json!({
            "cwd": "/work", "args": ["node", "app.js"], "title": "app",
            "env": {"NODE_OPTIONS": "--require boot.js", "GONE": null},
        }))
        .expect("a terminal");
        assert_eq!(terminal.args, ["node", "app.js"]);
        assert_eq!(terminal.kind, None);
        let env = terminal.env.expect("an environment");
        assert_eq!(env["NODE_OPTIONS"], "--require boot.js");
        // A variable that is null is one to take away.
        assert!(env["GONE"].is_null());
    }

    #[test]
    fn a_variable_is_set_by_its_parent_and_name() {
        let arguments = SetVariableArguments {
            variables_reference: 4,
            name: "x".to_owned(),
            value: "1 + 1".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&arguments).unwrap_or_default(),
            json!({"variablesReference": 4, "name": "x", "value": "1 + 1"})
        );
        let body: SetVariableBody =
            serde_json::from_value(json!({"value": "2", "type": "int"})).expect("a body");
        assert_eq!(body.type_name.as_deref(), Some("int"));
        assert_eq!(body.variables_reference, 0);
    }
}
