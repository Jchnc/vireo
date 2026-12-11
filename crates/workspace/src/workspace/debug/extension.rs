//! Debugging with an adapter an extension declares: reaching it, letting the extension's script
//! fill the configuration in, and telling the script what goes on in the session.
//!
//! Once the adapter is connected the session is like any other. Nothing in the debug view knows
//! where the adapter came from; only the few places that tell the extension what happens ask
//! which extension the session belongs to.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::future::{Either, select};
use serde_json::Value;
use vireo_dap::protocol::{Scopes, ScopesArguments, Variables, VariablesArguments};
use vireo_dap::{AdapterCommand, Client, Connection, DapError, LaunchConfig};
use vireo_extensions::{DebuggerConnection, Permission, Token};
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::launch::{Launch, traffic_log};
use crate::debug::model::FrameInfo;
use crate::debug_console::Tone;
use crate::extensions::{self, DebuggerSpec};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::workspace::Workspace;

/// How long a configuration provider may take to answer. It may ask the person something, so
/// this is long, and it only keeps a session from waiting for ever.
const PROVIDER_WAIT: Duration = Duration::from_secs(120);

/// What a script that reads a stopped program is told while there is none.
const NOT_STOPPED: &str = "No program of this extension's debuggers is stopped.";

/// The frames of the stopped thread, top first, as a script gets them: each is
/// `{ id, name, file, line, column }`, the last three when it is in a file.
fn stack_answer(frames: &[FrameInfo]) -> Value {
    Value::Array(
        frames
            .iter()
            .map(|frame| {
                let mut entry = serde_json::json!({ "id": frame.id, "name": frame.name });
                if let Some(place) = &frame.place {
                    entry["file"] = place.path.display().to_string().into();
                    entry["line"] = place.line.into();
                    entry["column"] = place.column.into();
                }
                entry
            })
            .collect(),
    )
}

/// The scopes of a frame that are cheap to read, with their variables, as a script gets them.
async fn read_scopes(client: &Client, frame_id: i64) -> Result<Value, String> {
    let scopes = client
        .request::<Scopes>(&ScopesArguments { frame_id })
        .await
        .map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    for scope in scopes.scopes.iter().filter(|scope| !scope.expensive) {
        let variables = client
            .request::<Variables>(&VariablesArguments {
                variables_reference: scope.variables_reference,
            })
            .await
            .map_err(|error| error.to_string())?;
        let variables: Vec<Value> = variables
            .variables
            .iter()
            .map(|variable| {
                serde_json::json!({
                    "name": variable.name,
                    "value": variable.value,
                    "type": variable.type_name,
                })
            })
            .collect();
        out.push(serde_json::json!({ "name": scope.name, "variables": variables }));
    }
    Ok(Value::Array(out))
}

/// Where the adapter of an extension is.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    /// A program to start.
    Start(AdapterCommand),
    /// An adapter that runs already, listening on a host and a port.
    Listening(String, u16),
}

/// How to get at the adapter a debugger declares, on this platform.
fn reach(spec: &DebuggerSpec) -> Result<Reach, String> {
    let debugger = &spec.debugger;
    if let Some(address) = &debugger.address {
        let (host, port) = address
            .rsplit_once(':')
            .and_then(|(host, port)| Some((host, port.parse::<u16>().ok()?)))
            .ok_or_else(|| format!("`{address}` is not a host and a port."))?;
        return Ok(Reach::Listening(host.to_owned(), port));
    }
    let launch = debugger.launch();
    let program = launch.program.ok_or_else(|| {
        format!(
            "{} has no adapter to start on this platform.",
            debugger.label
        )
    })?;
    // A path inside the extension is run from there, a bare name is looked for on the PATH.
    let program = if program.contains(['/', '\\']) {
        spec.dir.join(&program)
    } else {
        PathBuf::from(&program)
    };
    let folder = spec.dir.display().to_string();
    Ok(Reach::Start(AdapterCommand {
        program,
        args: launch
            .args
            .iter()
            .map(|arg| arg.replace("${extensionFolder}", &folder))
            .collect(),
        cwd: Some(spec.dir.clone()),
        env: launch.env,
        connection: match debugger.connection {
            DebuggerConnection::Stdio => Connection::Stdio,
            DebuggerConnection::Tcp => Connection::Tcp,
            DebuggerConnection::Server => Connection::Server,
        },
    }))
}

/// What the person is told of an adapter of an extension that could not be started.
fn failure_message(spec: &DebuggerSpec, error: &DapError) -> String {
    match error {
        DapError::NotFound(what) => format!(
            "{} needs `{what}`, which was not found. Put it on the PATH, or in the folder of \
             {}.",
            spec.debugger.label, spec.name
        ),
        other => other.to_string(),
    }
}

/// The debugger of an extension that debugs programs in `language`, compared ignoring case.
fn debugger_for<'a>(specs: &'a [DebuggerSpec], language: &str) -> Option<&'a DebuggerSpec> {
    specs.iter().find(|spec| {
        spec.debugger
            .languages
            .iter()
            .any(|debugged| debugged.eq_ignore_ascii_case(language))
    })
}

/// The debuggers among `specs` that debug a program in one of `languages`, the names of the
/// languages of the files of a folder, compared ignoring case, and that have a configuration to
/// start.
fn debuggers_for_languages<'a>(
    specs: &'a [DebuggerSpec],
    languages: &HashSet<String>,
) -> Vec<&'a DebuggerSpec> {
    specs
        .iter()
        .filter(|spec| {
            spec.debugger
                .languages
                .iter()
                .any(|language| languages.contains(&language.to_ascii_lowercase()))
        })
        .collect()
}

/// A debugger of an extension that F5 offers when nothing else says what to debug: the debugger,
/// the folder whose files it debugs and the configuration it starts with.
pub(super) struct Offer {
    pub root: PathBuf,
    pub spec: DebuggerSpec,
    pub config: LaunchConfig,
}

/// What starts `spec` when nothing else is chosen: its first configuration that launches a
/// program, in the folder `root`. A `program` that names a file that is not there is left out,
/// so that the extension's configuration provider, which knows better, fills it in.
fn first_launch(spec: &DebuggerSpec, root: &Path) -> Option<LaunchConfig> {
    let configuration = spec.debugger.configurations.iter().find(|configuration| {
        configuration.body.get("request").and_then(Value::as_str) != Some("attach")
    })?;
    let mut body = configuration.body.clone();
    let folder = root.display().to_string();
    let missing = body
        .get("program")
        .and_then(Value::as_str)
        .is_some_and(|program| {
            !Path::new(&program.replace("${workspaceFolder}", &folder)).exists()
        });
    if missing {
        body.remove("program");
    }
    serde_json::from_value(Value::Object(body)).ok()
}

impl Workspace {
    /// The debuggers of extensions that debug the languages of the files in the folders that
    /// are open, for what F5 offers when no file is open to say what to debug. Read from the
    /// lists of files the folders have, which are in memory.
    pub(super) fn extension_offers(&self, cx: &Context<Self>) -> Vec<Offer> {
        let specs = extensions::debuggers(cx);
        if specs.is_empty() {
            return Vec::new();
        }
        let registry = vireo_editor_view::languages(cx);
        let mut offers: Vec<Offer> = Vec::new();
        for project in &self.projects {
            let Some(index) = &project.index else {
                continue;
            };
            // One lookup for each kind of file name, not for each file.
            let kinds: HashSet<&str> = index
                .paths()
                .iter()
                .map(|path| path.rsplit_once('.').map_or("", |(_, extension)| extension))
                .collect();
            let languages: HashSet<String> = kinds
                .into_iter()
                .filter(|extension| !extension.is_empty())
                .filter_map(|extension| {
                    registry.for_path(Path::new(&format!("file.{extension}")), None)
                })
                .map(|language| language.name().to_ascii_lowercase())
                .collect();
            for spec in debuggers_for_languages(&specs, &languages) {
                let known = offers.iter().any(|offer| {
                    offer.spec.extension == spec.extension
                        && offer.spec.debugger.kind == spec.debugger.kind
                });
                if known {
                    continue;
                }
                if let Some(config) = first_launch(spec, &project.root) {
                    offers.push(Offer {
                        root: project.root.clone(),
                        spec: spec.clone(),
                        config,
                    });
                }
            }
        }
        offers
    }

    /// Offers the debuggers of extensions that fit the folders, in the quick input, when F5 has
    /// nothing else to start; the one that is picked starts with its first configuration.
    pub(super) fn offer_extension_debuggers(
        &mut self,
        offers: Vec<Offer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let several = self.has_several_folders();
        let items: Vec<QuickItem> = offers
            .iter()
            .map(|offer| QuickItem {
                label: format!("Debug with {}", offer.spec.debugger.label).into(),
                detail: if several {
                    format!(
                        "{} \u{b7} {}",
                        self.folder_label(&offer.root),
                        offer.spec.name
                    )
                } else {
                    offer.spec.name.clone()
                }
                .into(),
                ..QuickItem::default()
            })
            .collect();
        let options = QuickInputOptions {
            title: Some("Nothing to debug yet".into()),
            placeholder: "Pick a debugger for the files of this folder".into(),
            items,
            highlighted: Some(0),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            if let Some(offer) = item.and_then(|at| offers.into_iter().nth(at)) {
                let launch = Launch::Config(Box::new(offer.config));
                this.begin_debug(&launch, &offer.root, window, cx);
            }
        });
    }

    /// What F5 starts when no configuration is chosen and none could be: the debugger of an
    /// extension for the language of the file that is open, with its first configuration.
    pub(super) fn extension_fallback(&self, cx: &Context<Self>) -> Option<(PathBuf, Launch)> {
        let editor = self.active_editor()?.read(cx);
        let path = editor.path()?.to_path_buf();
        let root = self.root_for(&path)?.to_path_buf();
        let names = [
            editor.language().map(|language| language.name().to_owned()),
            vireo_language::scan::language_of(&path).map(str::to_owned),
        ];
        let specs = extensions::debuggers(cx);
        let spec = names
            .iter()
            .flatten()
            .find_map(|name| debugger_for(&specs, name))?;
        let config = first_launch(spec, &root)?;
        Some((root, Launch::Config(Box::new(config))))
    }

    /// Starts a session with the adapter of `spec`: first the script of its extension may fill
    /// the configuration in, then the adapter is started or reached.
    pub(super) fn connect_extension_adapter(
        &mut self,
        config: LaunchConfig,
        spec: DebuggerSpec,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if spec.debugger.runs_a_program()
            && !extensions::has_permission(&spec.extension, Permission::Process, cx)
        {
            let reason = format!(
                "{} runs a program, and {} was not allowed to.",
                spec.debugger.label, spec.name
            );
            self.debug_failed(id, &reason, window, cx);
            return;
        }
        let kind = spec.debugger.kind.clone();
        let given = config.passthrough_arguments(&kind);
        let answer = match extensions::resolve_debug_config(&kind, given, cx) {
            Ok(answer) => answer,
            Err(reason) => {
                self.debug_failed(id, &reason, window, cx);
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let timer = cx.background_executor().timer(PROVIDER_WAIT);
            let resolved = match select(answer, timer).await {
                Either::Left((Ok(resolution), _)) => resolution,
                Either::Left((Err(_), _)) => {
                    Err("the extension stopped before it answered".to_owned())
                }
                Either::Right(_) => Err("it did not answer".to_owned()),
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.extension_config_resolved(&spec, config, resolved, id, window, cx);
            });
        })
        .detach();
    }

    /// The script answered, or could not: go on with the configuration it made, or give up.
    fn extension_config_resolved(
        &mut self,
        spec: &DebuggerSpec,
        config: LaunchConfig,
        resolved: Result<Option<Value>, String>,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .debug
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != id)
        {
            // The session was given up while the script thought.
            return;
        }
        let config = match resolved {
            Ok(Some(mut filled)) => {
                // A table without entries is written as a list in the script's answer.
                if let Some(table) = filled.as_object_mut()
                    && table
                        .get("env")
                        .is_some_and(|env| env.as_array().is_some_and(Vec::is_empty))
                {
                    table.remove("env");
                }
                match serde_json::from_value::<LaunchConfig>(filled) {
                    Ok(filled) => LaunchConfig {
                        pre_launch_task: config.pre_launch_task,
                        adapter_path: config.adapter_path,
                        ..filled
                    },
                    Err(error) => {
                        let reason = format!(
                            "The configuration provider of {} made a configuration that cannot \
                             be read: {error}",
                            spec.name
                        );
                        self.debug_failed(id, &reason, window, cx);
                        return;
                    }
                }
            }
            Ok(None) => {
                self.debug.pending = None;
                self.end_debug_session(false, cx);
                self.debug.console.update(cx, |console, cx| {
                    console.print("Debugging was not started.", Tone::Note, cx);
                });
                return;
            }
            Err(message) => {
                let reason = format!(
                    "The configuration provider of {} failed: {message}",
                    spec.name
                );
                self.debug_failed(id, &reason, window, cx);
                return;
            }
        };
        self.start_extension_adapter(spec, config, id, window, cx);
    }

    /// Starts the adapter, or connects to the one that runs, and begins the session.
    fn start_extension_adapter(
        &mut self,
        spec: &DebuggerSpec,
        config: LaunchConfig,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reach = match reach(spec) {
            Ok(reach) => reach,
            Err(reason) => {
                self.debug_failed(id, &reason, window, cx);
                return;
            }
        };
        let (sink, traffic) = traffic_log();
        let log = self.forward_traffic(traffic, cx);
        let spec = spec.clone();
        cx.spawn_in(window, async move |this, cx| {
            let connected = cx
                .background_spawn(async move {
                    match reach {
                        Reach::Start(command) => Client::spawn(&command, Some(sink)),
                        Reach::Listening(host, port) => {
                            Client::connect_tcp(&host, port, Some(sink))
                        }
                    }
                })
                .await
                .map_err(|error| DapError::Config(failure_message(&spec, &error)));
            let _ = this.update_in(cx, |this, window, cx| {
                let arguments = config.passthrough_arguments(&spec.debugger.kind);
                let connected = connected.map(|(client, events)| {
                    (client, events, spec.debugger.kind.clone(), Ok(arguments))
                });
                this.session_connected(id, &config, connected, log, window, cx);
            });
        })
        .detach();
    }

    /// Answers a request of the script to the adapter of the running session, which must be
    /// one of the extension's own.
    pub(in crate::workspace) fn extension_debug_request(
        &mut self,
        extension: &str,
        command: String,
        arguments: Value,
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.extension_client(extension) else {
            if let Some(token) = token {
                let none = "No debugging session of this extension is running.".to_owned();
                extensions::answer(&token, Err(none), cx);
            }
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let answer = client.custom_request(&command, arguments).await;
            let _ = this.update(cx, |_, cx| {
                if let Some(token) = token {
                    extensions::answer(&token, answer.map_err(|error| error.to_string()), cx);
                }
            });
        })
        .detach();
    }

    /// Answers the script that reads the call stack of the stopped program: what was read of
    /// it already, so no request goes to the adapter.
    pub(in crate::workspace) fn extension_debug_stack(
        &mut self,
        extension: &str,
        token: &Token,
        cx: &mut Context<Self>,
    ) {
        let answer = self
            .extension_stack(extension)
            .map(|(frames, _)| stack_answer(&frames))
            .ok_or_else(|| NOT_STOPPED.to_owned());
        extensions::answer(token, answer, cx);
    }

    /// Answers the script that reads the variables of the frame that is looked at: the scopes
    /// that are cheap to read, each with its variables.
    pub(in crate::workspace) fn extension_debug_variables(
        &mut self,
        extension: &str,
        token: Token,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = self
            .extension_stack(extension)
            .and_then(|(_, frame)| Some((self.extension_client(extension)?, frame?)));
        let Some((client, frame_id)) = read else {
            extensions::answer(&token, Err(NOT_STOPPED.to_owned()), cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let answer = read_scopes(&client, frame_id).await;
            let _ = this.update(cx, |_, cx| extensions::answer(&token, answer, cx));
        })
        .detach();
    }

    /// Starts the session a script asked for, in the project that is open.
    pub(in crate::workspace) fn extension_start_debugging(
        &mut self,
        extension: &str,
        mut config: Value,
        token: Option<Token>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = (|| {
            let root = self
                .active_project(cx)
                .map(|project| project.root.clone())
                .ok_or("Open a folder to debug in.")?;
            if let Some(table) = config.as_object_mut() {
                table
                    .entry("name")
                    .or_insert_with(|| Value::String("Debug".to_owned()));
            }
            let config: LaunchConfig =
                serde_json::from_value(config).map_err(|error| error.to_string())?;
            let owned = config
                .adapter
                .as_deref()
                .and_then(|kind| extensions::debugger_owner(kind, cx))
                .is_some_and(|owner| owner == extension);
            let may_run = extensions::has_permission(extension, Permission::Process, cx);
            script_may_start(&config, owned, may_run)?;
            Ok((root, config))
        })();
        let answer = match started {
            Ok((root, config)) => {
                self.begin_debug(&Launch::Config(Box::new(config)), &root, window, cx);
                Ok(Value::Bool(true))
            }
            Err(reason) => Err(reason),
        };
        if let Some(token) = token {
            extensions::answer(&token, answer, cx);
        }
    }
}

/// Why a script may not start a session with `config`, when it may not: it is for its own
/// debuggers, and it may have a task of the folder run first, which is a command, only with the
/// permission that `vireo.tasks` asks for.
fn script_may_start(config: &LaunchConfig, owned: bool, may_run: bool) -> Result<(), String> {
    if !owned {
        return Err("A script starts sessions of its own debuggers only.".to_owned());
    }
    if config.pre_launch_task.is_some() && !may_run {
        return Err(
            "A script runs a task of the folder only with the `process` permission.".to_owned(),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::mpsc;

    use serde_json::json;
    use vireo_extensions::{DebugEvent, DebuggerContribution, Host, Request, load_dir};
    use vireo_lsp::{Frame, encode_frame, read_frame};

    use super::*;
    use crate::debug::model::Place;

    fn spec(debugger: Value) -> DebuggerSpec {
        DebuggerSpec {
            extension: "acme.dbg".to_owned(),
            name: "Dbg".to_owned(),
            dir: Path::new("/extensions/acme.dbg").to_path_buf(),
            debugger: serde_json::from_value::<DebuggerContribution>(debugger).expect("a debugger"),
        }
    }

    #[test]
    fn a_script_runs_a_task_of_the_folder_before_a_session_only_with_the_process_permission() {
        let plain: LaunchConfig =
            serde_json::from_value(json!({ "name": "A", "adapter": "dart" })).expect("config");
        let with_task: LaunchConfig = serde_json::from_value(
            json!({ "name": "A", "adapter": "dart", "preLaunchTask": "build" }),
        )
        .expect("config");
        assert!(script_may_start(&plain, true, false).is_ok());
        assert!(script_may_start(&with_task, true, true).is_ok());
        assert!(script_may_start(&with_task, true, false).is_err());
        assert!(script_may_start(&plain, false, true).is_err());
    }

    #[test]
    fn a_program_in_the_extension_runs_from_there_and_a_name_is_left_to_the_path() {
        let inside = spec(json!({
            "type": "a", "label": "A", "program": "bin/adapter",
            "args": ["--root", "${extensionFolder}"], "connection": "tcp",
        }));
        let Ok(Reach::Start(command)) = reach(&inside) else {
            panic!("a program to start");
        };
        assert!(command.program.starts_with("/extensions/acme.dbg"));
        assert!(command.program.ends_with("adapter"));
        assert!(command.args[1].contains("acme.dbg"));
        assert_eq!(command.connection, Connection::Tcp);

        let named = spec(json!({ "type": "a", "label": "A", "program": "dart" }));
        let Ok(Reach::Start(command)) = reach(&named) else {
            panic!("a program to start");
        };
        assert_eq!(command.program, Path::new("dart"));
    }

    #[test]
    fn a_language_picks_the_first_debugger_that_names_it_ignoring_case() {
        let dart =
            spec(json!({ "type": "d", "label": "D", "program": "d", "languages": ["Dart"] }));
        let specs = [dart];
        assert!(debugger_for(&specs, "dart").is_some());
        assert!(debugger_for(&specs, "Rust").is_none());
    }

    #[test]
    fn the_debuggers_offered_are_those_for_languages_the_files_are_in() {
        let dart = spec(
            json!({ "type": "d", "label": "D", "program": "d", "languages": ["Dart", "Flutter"] }),
        );
        let zig = spec(json!({ "type": "z", "label": "Z", "program": "z", "languages": ["Zig"] }));
        let none = spec(json!({ "type": "n", "label": "N", "program": "n" }));
        let specs = [dart, zig, none];
        let present: HashSet<String> = ["rust", "dart"].map(str::to_owned).into();
        let offered = debuggers_for_languages(&specs, &present);
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].debugger.kind, "d");
        assert!(debuggers_for_languages(&specs, &HashSet::new()).is_empty());
    }

    #[test]
    fn the_first_launch_skips_attaching_and_a_program_that_is_not_there() {
        let folder = tempfile::tempdir().expect("a folder");
        let dart = spec(json!({
            "type": "d", "label": "D", "program": "d", "languages": ["Dart"],
            "configurations": [
                { "label": "Attach", "body": { "name": "Attach", "request": "attach" } },
                { "label": "Run", "body": { "name": "Run", "program": "${workspaceFolder}/bin/main.dart", "args": ["x"] } }
            ]
        }));
        let config = first_launch(&dart, folder.path()).expect("a configuration");
        assert_eq!(config.name, "Run");
        assert_eq!(config.program, None);
        assert_eq!(config.args, ["x"]);

        std::fs::create_dir_all(folder.path().join("bin")).expect("folders");
        std::fs::write(folder.path().join("bin/main.dart"), "").expect("a program");
        let config = first_launch(&dart, folder.path()).expect("a configuration");
        assert_eq!(
            config.program.as_deref(),
            Some("${workspaceFolder}/bin/main.dart")
        );
    }

    #[test]
    fn an_adapter_that_runs_already_is_reached_by_its_address() {
        let listening = spec(json!({ "type": "a", "label": "A", "address": "127.0.0.1:4711" }));
        assert_eq!(
            reach(&listening),
            Ok(Reach::Listening("127.0.0.1".to_owned(), 4711))
        );
    }

    #[test]
    fn a_missing_adapter_says_where_it_was_looked_for() {
        let spec = spec(json!({ "type": "a", "label": "Alpha", "program": "alpha" }));
        let message = failure_message(&spec, &DapError::NotFound("alpha".to_owned()));
        assert!(message.contains("Alpha needs `alpha`") && message.contains("PATH"));
    }

    /// An adapter that answers the questions of a script that reads a stopped program: the
    /// scopes of a frame, one that is cheap to read and one that is not, and the variables of
    /// the first.
    fn fake_adapter(stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().expect("a clone"));
        let mut writer = stream;
        let mut seq = 0;
        while let Ok(Frame::Message(body)) = read_frame(&mut reader) {
            let request: Value = serde_json::from_slice(&body).expect("a request");
            let answer = match request["command"].as_str() {
                Some("scopes") => json!({"scopes": [
                    {"name": "Locals", "variablesReference": 1, "expensive": false},
                    {"name": "Globals", "variablesReference": 2, "expensive": true},
                ]}),
                Some("variables") => json!({"variables": [
                    {"name": "total", "value": "6", "type": "int", "variablesReference": 0},
                    {"name": "label", "value": "\"sum\"", "variablesReference": 0},
                ]}),
                _ => json!({}),
            };
            seq += 1;
            let response = json!({
                "seq": seq, "type": "response", "request_seq": request["seq"],
                "command": request["command"], "success": true, "body": answer,
            });
            if std::io::Write::write_all(&mut writer, &encode_frame(&response)).is_err() {
                return;
            }
        }
    }

    /// An extension whose script reads the stack and then the variables whenever the program
    /// stops, and says what it was told.
    const READER: &str = r#"
vireo.debug.register_config_provider("dbg", function() end)
vireo.debug.on("stopped", function()
	vireo.debug.stack(function(frames, err)
		if err then
			vireo.window.show_message("stack failed: " .. err)
			return
		end
		local names = {}
		for _, frame in frames do
			table.insert(names, `{frame.name} {frame.file or "-"}:{frame.line or 0}`)
		end
		vireo.window.show_message("stack: " .. table.concat(names, " | "))
		vireo.debug.variables(function(scopes, err2)
			if err2 then
				vireo.window.show_message("variables failed: " .. err2)
				return
			end
			local seen = {}
			for _, scope in scopes do
				for _, variable in scope.variables do
					table.insert(seen, `{scope.name}.{variable.name}={variable.value}:{variable.type or "?"}`)
				end
			end
			vireo.window.show_message("variables: " .. table.concat(seen, " "))
		end)
	end)
end)
"#;

    #[test]
    fn a_script_reads_the_stack_and_the_variables_of_a_stopped_program_from_its_adapter() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("the client");
            fake_adapter(stream);
        });
        let (client, _events) =
            Client::connect_tcp("127.0.0.1", port, None).expect("the adapter answers");

        let folder = tempfile::tempdir().expect("a folder");
        let dir = folder.path().join("reader");
        std::fs::create_dir_all(&dir).expect("a folder");
        std::fs::write(
            dir.join("extension.toml"),
            "id = \"acme.dbg\"\nname = \"Dbg\"\nversion = \"1.0.0\"\nmain = \"init.luau\"\n\n\
             [[debuggers]]\ntype = \"dbg\"\nlabel = \"Dbg\"\naddress = \"127.0.0.1:1\"\n",
        )
        .expect("a manifest");
        std::fs::write(dir.join("init.luau"), READER).expect("a script");
        let (extensions, errors) = load_dir(folder.path());
        assert!(errors.is_empty(), "{errors:?}");
        let (sender, received) = mpsc::channel();
        let host = Host::new(move |request| {
            let _ = sender.send(request);
        });
        host.register(&extensions);
        // The extension runs once something asks it to.
        let started = host
            .resolve_debug_config("dbg", json!({"name": "Run", "type": "dbg"}))
            .expect("a debugger of the extension");
        let _ = futures::executor::block_on(started);

        let frames = [
            FrameInfo {
                id: 7,
                name: "total".to_owned(),
                place: Some(Place {
                    path: PathBuf::from("/work/app.go"),
                    line: 12,
                    column: 3,
                }),
                subtle: false,
            },
            FrameInfo {
                id: 8,
                name: "main".to_owned(),
                place: None,
                subtle: true,
            },
        ];
        // The window answers what the script asks, as `extension_debug_stack` and
        // `extension_debug_variables` do while a program of the extension is stopped, or says
        // that none is.
        let say = |stopped: bool| {
            host.debug_event(
                "acme.dbg",
                DebugEvent::Stopped {
                    reason: "breakpoint".to_owned(),
                    description: None,
                    thread: Some(1),
                    location: None,
                },
            );
            let mut said = Vec::new();
            while said.len() < if stopped { 2 } else { 1 } {
                match received
                    .recv_timeout(Duration::from_secs(10))
                    .expect("a request")
                {
                    Request::DebugStack { token, .. } => {
                        let answer = stopped
                            .then(|| stack_answer(&frames))
                            .ok_or_else(|| NOT_STOPPED.to_owned());
                        host.answer(&token, answer);
                    }
                    Request::DebugVariables { token, .. } => {
                        let answer =
                            futures::executor::block_on(read_scopes(&client, frames[0].id));
                        host.answer(&token, answer);
                    }
                    Request::ShowMessage { text, .. } => said.push(text),
                    other => panic!("unexpected {other:?}"),
                }
            }
            said
        };

        let said = say(true);

        assert_eq!(said[0], "stack: total /work/app.go:12 | main -:0");
        // Only the scopes that are cheap to read, each with its variables as the adapter gave
        // them, a variable without a type having none.
        assert_eq!(
            said[1],
            "variables: Locals.total=6:int Locals.label=\"sum\":?"
        );
        // With no program stopped the script is told so, and asks for nothing else.
        let said = say(false);
        assert_eq!(said, [format!("stack failed: {NOT_STOPPED}")], "{said:?}");
    }
}
