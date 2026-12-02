//! Starting a session: what to debug, building it or running the task that comes first,
//! finding the adapter, and connecting to it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc;
use vireo_dap::adapter::{self, Adapter};
use vireo_dap::java;
use vireo_dap::session::Plan;
use vireo_dap::{AdapterKind, Client, DapError, Direction, Events, LaunchConfig, LogSink};
use vireo_editor_view::{Runnable, RunnableKind};
use vireo_lsp::LanguageServer;
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{AppContext as _, Context, Window};
use vireo_ui::toast::Toast;

use super::explorer;
use super::go;
use super::jvm::{self, Jvm};
use crate::actions::{RestartDebugging, StartDebugging, StopDebugging};
use crate::debug::cargo_build::{Build, Executable};
use crate::debug::model::Phase;
use crate::debug_console::Tone;
use crate::tasks::Task;
use crate::tasks::detect::{TargetKind, read_targets};
use crate::tasks::runnable::{Select, Setup, rust_name};
use crate::tasks::status::Outcome;
use crate::trust::Limit;
use crate::workspace::tasks::notify;
use crate::workspace::{Workspace, restricted};

/// What to debug.
#[derive(Clone)]
pub(in crate::workspace) enum Launch {
    /// An entry of the launch file.
    Config(Box<LaunchConfig>),
    /// A Rust program or its tests, which are built first.
    Cargo(Box<Cargo>),
    /// A Java or Kotlin program, built first, or tests that a build tool runs.
    Jvm(Box<Jvm>),
    /// A Go program of the folder, which Delve builds itself.
    Go(Box<LaunchConfig>),
}

/// A Rust program or tests, and how to build and run them.
#[derive(Clone)]
pub(in crate::workspace) struct Cargo {
    pub build: Build,
    /// What the list and the session call it.
    pub name: String,
    /// Words passed to the program.
    pub args: Vec<String>,
    /// The folder of the Cargo project, when it is not the one that is open: a package of a
    /// folder of projects, as the Test Explorer lists them.
    pub dir: Option<PathBuf>,
}

impl Launch {
    pub(in crate::workspace) fn name(&self) -> String {
        match self {
            Self::Config(config) | Self::Go(config) => config.name.clone(),
            Self::Cargo(cargo) => cargo.name.clone(),
            Self::Jvm(jvm) => jvm.name.clone(),
        }
    }

    /// Where the entry comes from, for the list.
    pub(in crate::workspace) fn source(&self) -> &'static str {
        match self {
            Self::Config(_) => "launch.json",
            Self::Cargo(_) => "cargo",
            Self::Jvm(_) => "java",
            Self::Go(_) => "go",
        }
    }
}

/// What a session waits for before it starts.
pub(in crate::workspace) struct Pending {
    /// The folder the program is debugged in.
    pub root: PathBuf,
    /// The key of the task that has to end well first, until it does.
    pub task: Option<String>,
    pub launch: Launch,
    /// What builds a Java or Kotlin program, while it builds.
    pub plan: Option<vireo_jvm::plan::Plan>,
    /// Which attempt it is, so that the answer of one that was given up is dropped.
    pub id: u64,
}

/// The programs of the project at `root`: one for each binary of a Cargo project, which takes
/// asking cargo, and for each Java or Kotlin class with a `main`. Cargo is asked only when
/// `ask_cargo` is set, which a folder that is not trusted does not allow. Runs cargo, so it
/// belongs in the background.
pub(in crate::workspace) fn programs_of(root: &Path, ask_cargo: bool) -> Vec<Launch> {
    let mut programs = if ask_cargo {
        cargo_programs(root)
    } else {
        Vec::new()
    };
    programs.extend(jvm::programs_of(root));
    programs.extend(go::programs_of(root));
    programs
}

/// The binaries of the Cargo project at `root`.
fn cargo_programs(root: &Path) -> Vec<Launch> {
    if !root.join("Cargo.toml").is_file() {
        return Vec::new();
    }
    read_targets(root)
        .into_iter()
        .filter(|target| target.kind == TargetKind::Bin)
        .map(|target| {
            Launch::Cargo(Box::new(Cargo {
                build: Build {
                    package: target.package,
                    select: Select::Bin(target.name.clone()),
                    tests: false,
                },
                name: format!("Debug {}", target.name),
                args: Vec::new(),
                dir: None,
            }))
        })
        .collect()
}

/// What debugs the item a run button stands for in the file `file`, which is `setup`.
pub(in crate::workspace) fn launch_for(
    runnable: &Runnable,
    setup: &Setup,
    file: &Path,
    root: &Path,
) -> Result<Launch, String> {
    let name = file
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    match setup {
        Setup::Rust {
            package,
            select,
            module,
        } => {
            let tests = runnable.kind != RunnableKind::Main;
            if !tests && !matches!(select, Select::Bin(_) | Select::Example(_)) {
                return Err(
                    "Only the main function of a binary or an example can be debugged.".to_owned(),
                );
            }
            let full = rust_name(module, runnable);
            let args = match runnable.kind {
                RunnableKind::Main | RunnableKind::Request => Vec::new(),
                RunnableKind::Test => vec![full, "--exact".to_owned(), "--nocapture".to_owned()],
                RunnableKind::Group => vec![format!("{full}::"), "--nocapture".to_owned()],
            };
            let what = runnable.path.join("::");
            Ok(Launch::Cargo(Box::new(Cargo {
                build: Build {
                    package: package.clone(),
                    select: select.clone(),
                    tests,
                },
                name: if tests {
                    format!("{what} ({name})")
                } else {
                    name
                },
                args,
                dir: None,
            })))
        }
        Setup::Python { file: script } if runnable.kind == RunnableKind::Main => {
            let config = LaunchConfig {
                name,
                adapter: Some(AdapterKind::DebugPy.id().to_owned()),
                program: Some(root.join(script).display().to_string()),
                ..LaunchConfig::default()
            };
            Ok(Launch::Config(Box::new(config)))
        }
        Setup::Python { file: script } => Ok(explorer::python_test(runnable, script, &name, root)),
        Setup::JavaScript { .. } => explorer::javascript(runnable, setup, &name),
        Setup::Go { cwd, package } => Ok(go_item(runnable, &name, cwd, package)),
        Setup::Java { file: source, .. } if runnable.kind == RunnableKind::Main => {
            Ok(Jvm::program(name, root.join(source)))
        }
        Setup::Java { .. } => Err(
            "The tests of Java and Kotlin are debugged from the Test Explorer, which knows how \
             the project runs them."
                .to_owned(),
        ),
    }
}

/// What debugs the program or the test that a run button of a Go file stands for: Delve builds the
/// package of the file, which `package` names (`.` or `./sub/dir`) from the module's folder `cwd`.
fn go_item(runnable: &Runnable, name: &str, cwd: &Path, package: &str) -> Launch {
    let relative = if package == "." {
        ""
    } else {
        package.strip_prefix("./").unwrap_or(package)
    };
    let folder = cwd.join(relative);
    let what = runnable.path.join("::");
    let config = match runnable.kind {
        RunnableKind::Test => {
            let pattern = go::exact(&[what.as_str()]);
            go::tests(format!("{what} ({name})"), &folder, Some(&pattern))
        }
        _ => go::program(name.to_owned(), &folder),
    };
    Launch::Config(Box::new(config))
}

/// Whether `wanted`, as a launch file names the task of its folder to run first, is `task`:
/// by its key, with or without the folder a window of several adds, by its name or by the
/// words lists show it as.
fn names_task(task: &Task, wanted: &str) -> bool {
    task.key() == wanted
        || task.local_key() == wanted
        || task.name == wanted
        || task.label() == wanted
}

impl Workspace {
    /// F5: starts what is chosen, or lets a stopped program go on.
    pub(super) fn start_debugging(
        &mut self,
        _: &StartDebugging,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_or_continue(window, cx);
    }

    pub(super) fn start_or_continue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.debug.phase() {
            Phase::Stopped => self.debug_resume(cx),
            Phase::Idle => self.start_selected(window, cx),
            Phase::Starting | Phase::Running => {}
        }
    }

    pub(super) fn stop_debugging(
        &mut self,
        _: &StopDebugging,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_debug_session(true, cx);
    }

    /// Starts the program again: in the session when the adapter can, which keeps it, and
    /// otherwise by ending the session and beginning another.
    pub(super) fn restart_debugging(
        &mut self,
        _: &RestartDebugging,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.debug_restart_in_place(window, cx) {
            self.restart_from_scratch(window, cx);
        }
    }

    /// Ends the session and begins it again, or begins the one that is chosen when there was
    /// none.
    pub(super) fn restart_from_scratch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((root, launch)) = self.debug.last.clone() else {
            self.start_selected(window, cx);
            return;
        };
        self.end_debug_session(true, cx);
        self.begin_debug(&launch, &root, window, cx);
    }

    /// Starts the configuration that is chosen.
    fn start_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let launch = self.chosen_launch().and_then(|chosen| {
            let launches = self
                .debug
                .launches
                .iter()
                .find(|launches| launches.root == chosen.root)?;
            Some((chosen.root, launches.find(&chosen.name)?))
        });
        let Some((root, launch)) = launch.or_else(|| self.extension_fallback(cx)) else {
            // Nothing is open to say what to debug: the debuggers of extensions for the files
            // of the folder are offered, calmly, in the quick input.
            let offers = self.extension_offers(cx);
            if !offers.is_empty() {
                self.offer_extension_debuggers(offers, window, cx);
                return;
            }
            self.show_debug_view(window, cx);
            notify(
                window,
                cx,
                "There is nothing to debug here. Configure Launch adds a configuration, and the \
                 play buttons of a Rust file have a Debug command.",
            );
            return;
        };
        self.begin_debug(&launch, &root, window, cx);
    }

    /// Starts debugging `launch` in the folder `root`: first what it needs built or run, then
    /// the adapter.
    pub(in crate::workspace) fn begin_debug(
        &mut self,
        launch: &Launch,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if restricted::blocked(&mut self.restricted, root, Limit::Debugging, window, cx) {
            return;
        }
        // An entry of the launch file for a program of Java or Kotlin is built like the rest.
        let launch = match launch {
            Launch::Config(config) => jvm::from_config(config, root)
                .map_or_else(|| launch.clone(), |jvm| Launch::Jvm(Box::new(jvm))),
            other => other.clone(),
        };
        let launch = &launch;
        self.end_debug_session(true, cx);
        self.debug.next_session += 1;
        let id = self.debug.next_session;
        self.debug.last = Some((root.to_path_buf(), launch.clone()));
        self.debug.running_in = Some(root.to_path_buf());
        self.debug.console.update(cx, |console, cx| {
            console.start_afresh(cx);
            // The names of the entries of the list say what is done already.
            let name = launch.name();
            let shown = name.strip_prefix("Debug ").unwrap_or(&name);
            console.print(&format!("Debugging {shown}"), Tone::Note, cx);
        });
        self.debug_phase(Phase::Starting, None, cx);
        let mut pending = Pending {
            root: root.to_path_buf(),
            task: None,
            launch: launch.clone(),
            plan: None,
            id,
        };
        match launch {
            Launch::Cargo(cargo) => {
                let mut task = cargo.build.task(&cargo.name);
                // The build runs in the folder the program is of.
                let project = cargo.dir.as_deref().unwrap_or(root);
                task.cwd.get_or_insert_with(|| project.to_path_buf());
                pending.task = Some(task.key());
                self.debug.pending = Some(pending);
                self.start_task(task, window, cx);
            }
            Launch::Jvm(jvm) => {
                self.debug.pending = Some(pending);
                self.begin_jvm(jvm, root, id, window, cx);
            }
            Launch::Config(config) | Launch::Go(config) => {
                self.debug.pending = Some(pending);
                if let Some(wanted) = &config.pre_launch_task {
                    self.run_pre_launch_task(wanted, root, id, window, cx);
                } else {
                    self.connect_adapter(config.as_ref().clone().resolved(root), id, window, cx);
                }
            }
        }
    }

    /// Runs the task of the folder `root` that `wanted` names, by its key or its name.
    fn run_pre_launch_task(
        &mut self,
        wanted: &str,
        root: &Path,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (wanted, root) = (wanted.to_owned(), root.to_path_buf());
        self.read_tasks(window, cx, move |this, window, cx| {
            let found = this
                .found_tasks()
                .into_iter()
                .filter(|task| task.scope.as_ref().is_none_or(|scope| scope.root == root))
                .find(|task| names_task(task, &wanted));
            let Some(task) = found else {
                this.debug_failed(
                    id,
                    &format!("The task \"{wanted}\" of preLaunchTask does not exist."),
                    window,
                    cx,
                );
                return;
            };
            if let Some(pending) = this
                .debug
                .pending
                .as_mut()
                .filter(|pending| pending.id == id)
            {
                pending.task = Some(task.key());
                this.start_task(task, window, cx);
            }
        });
    }

    /// A task ended: the session that waited for it goes on, or is given up.
    pub(in crate::workspace) fn debug_task_exited(
        &mut self,
        key: &str,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiting = self
            .debug
            .pending
            .as_ref()
            .is_some_and(|pending| pending.task.as_deref() == Some(key));
        if !waiting {
            return;
        }
        let Some(mut pending) = self.debug.pending.take() else {
            return;
        };
        let tests = matches!(&pending.launch, Launch::Jvm(jvm) if matches!(jvm.target, jvm::Target::Tests { .. }));
        if tests {
            self.debug.test_task = None;
        }
        if outcome != Outcome::Succeeded || tests {
            let reason = match (outcome, tests) {
                (Outcome::Stopped, _) => "The build was stopped.",
                (Outcome::Succeeded, true) => "The tests ended without stopping at a breakpoint.",
                (_, true) => "The build failed, so the tests were not run.",
                _ => "The build failed, so the program was not started.",
            };
            self.debug_failed(pending.id, reason, window, cx);
            return;
        }
        pending.task = None;
        let (id, launch, root) = (pending.id, pending.launch.clone(), pending.root.clone());
        let plan = pending.plan.take();
        self.debug.pending = Some(pending);
        match launch {
            Launch::Jvm(jvm) => match plan {
                Some(plan) => self.jvm_build_next(id, &jvm, plan, window, cx),
                None => self.debug_failed(id, "The build did not say what to run.", window, cx),
            },
            Launch::Config(config) | Launch::Go(config) => {
                self.connect_adapter(config.resolved(&root), id, window, cx);
            }
            Launch::Cargo(cargo) => {
                let at = cargo.dir.clone().unwrap_or_else(|| root.clone());
                cx.spawn_in(window, async move |this, cx| {
                    let build = cargo.build.clone();
                    let found = cx
                        .background_spawn(async move { build.executable(&at) })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| match found {
                        Ok(program) => {
                            this.debug_test_executable(&program.path);
                            let config = cargo_config(&cargo, &program, &root);
                            this.connect_adapter(config, id, window, cx);
                        }
                        Err(reason) => this.debug_failed(id, &reason, window, cx),
                    });
                })
                .detach();
            }
        }
    }

    /// Finds the adapter for `config`, starts it, and connects to it.
    pub(super) fn connect_adapter(
        &mut self,
        config: LaunchConfig,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extension = config
            .adapter
            .as_deref()
            .and_then(|name| crate::extensions::debugger(name, cx));
        if let Some(spec) = extension {
            self.connect_extension_adapter(config, spec, id, window, cx);
            return;
        }
        let kinds = match config.adapters() {
            Ok(kinds) => kinds,
            Err(error) => {
                self.debug_failed(id, &error.to_string(), window, cx);
                return;
            }
        };
        if kinds == [AdapterKind::JavaDebug] {
            self.connect_java(config, id, window, cx);
            return;
        }
        let (sink, traffic) = traffic_log();
        let path = config.adapter_path.clone().map(PathBuf::from);
        let server = config.server_address();
        let log = self.forward_traffic(traffic, cx);
        cx.spawn_in(window, async move |this, cx| {
            let connected = cx
                .background_spawn(async move {
                    match server {
                        Some((host, port)) => Client::connect_tcp(&host, port, Some(sink))
                            .map(|(client, events)| (client, events, AdapterKind::DebugPy)),
                        None => connect(&kinds, path.as_deref(), sink),
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_connected(id, &config, connected, log, window, cx);
            });
        })
        .detach();
    }

    /// Starts the Java debugger, which is a plugin of the Java language server: the server is
    /// asked which class to run and where its classes are, and to start a debug server, which
    /// the session connects to as it does to any adapter.
    fn connect_java(
        &mut self,
        config: LaunchConfig,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.debug.running_in.clone().unwrap_or_default();
        let source = config
            .program
            .as_deref()
            .map(PathBuf::from)
            .filter(|path| path.extension().is_some_and(|ext| ext == "java"));
        let probe = source.clone().unwrap_or_else(|| root.join("Main.java"));
        let Some((_, server)) = self.server_for("Java", &probe, window, cx) else {
            let hint = AdapterKind::JavaDebug.install_hint();
            let message = format!("The Java language server could not be started. {hint}");
            self.debug_failed(id, &message, window, cx);
            return;
        };
        if let Some(source) = &source {
            self.open_java_source(&server, source);
        }
        let (sink, traffic) = traffic_log();
        let log = self.forward_traffic(traffic, cx);
        cx.spawn_in(window, async move |this, cx| {
            let (config, connected) = cx
                .background_spawn(async move {
                    prepare_java(&server, &root, config, source.as_deref(), sink)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.debug_connected(id, &config, connected, log, window, cx);
            });
        })
        .detach();
    }

    /// Shows the traffic of the connection in the console, as it comes.
    pub(super) fn forward_traffic(
        &self,
        mut traffic: mpsc::UnboundedReceiver<(Direction, String)>,
        cx: &mut Context<Self>,
    ) -> vireo_ui::gpui::Task<()> {
        let console = self.debug.console.downgrade();
        cx.spawn(async move |_, cx| {
            while let Some((direction, text)) = traffic.next().await {
                let shown = console.update(cx, |console, cx| {
                    console.log_traffic(direction, &text, cx);
                });
                if shown.is_err() {
                    break;
                }
            }
        })
    }

    /// The adapter of a kind Vireo knows started, or could not.
    fn debug_connected(
        &mut self,
        id: u64,
        config: &LaunchConfig,
        connected: Result<(Client, Events, AdapterKind), DapError>,
        log: vireo_ui::gpui::Task<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let connected = match connected {
            Ok((client, events, kind)) => {
                Ok((client, events, kind.id().to_owned(), config.arguments(kind)))
            }
            Err(error) => Err(error),
        };
        self.session_connected(id, config, connected, log, window, cx);
    }

    /// An adapter started, or could not: the session begins, with the name the adapter goes
    /// by and the arguments of its `launch` or `attach` request.
    pub(super) fn session_connected(
        &mut self,
        id: u64,
        config: &LaunchConfig,
        connected: Result<(Client, Events, String, Result<serde_json::Value, DapError>), DapError>,
        log: vireo_ui::gpui::Task<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self
            .debug
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == id);
        let (client, events, adapter_id, arguments) = match connected {
            Ok(connected) if current => connected,
            Ok((client, ..)) => {
                // The session was given up while the adapter started.
                client.close(true);
                return;
            }
            Err(error) => {
                if current {
                    self.debug_failed(id, &adapter_message(&error), window, cx);
                }
                return;
            }
        };
        self.debug.pending = None;
        let plan = arguments.map(|arguments| Plan {
            exception_filters: self
                .debug
                .running_in
                .clone()
                .and_then(|folder| self.remembered_exception_filters(&folder, &adapter_id)),
            adapter_id,
            arguments,
            attach: config.request == vireo_dap::RequestKind::Attach,
            breakpoints: self.debug.breakpoints.clone(),
        });
        match plan {
            Ok(plan) => self.attach_session(id, (client, events), plan, log, window, cx),
            Err(error) => {
                client.close(true);
                self.debug_failed(id, &error.to_string(), window, cx);
            }
        }
    }

    /// The session could not start, or its build failed: says so and goes back to idle.
    pub(super) fn debug_failed(
        &mut self,
        id: u64,
        reason: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.debug_failed_with(id, "Debugging could not start", reason, None, window, cx);
    }

    /// As [`debug_failed`](Self::debug_failed), with a title of its own and, when it can be
    /// mended, the button of a page that says how: its label and its address.
    pub(super) fn debug_failed_with(
        &mut self,
        id: u64,
        title: &str,
        reason: &str,
        fix: Option<(&'static str, &'static str)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .debug
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id != id)
        {
            return;
        }
        self.debug.pending = None;
        self.end_debug_session(false, cx);
        self.debug.console.update(cx, |console, cx| {
            console.print(reason, Tone::Failure, cx);
        });
        let mut toast = Toast::error(reason.to_owned()).title(title.to_owned());
        if let Some((label, address)) = fix {
            toast = toast
                .action(label, ButtonKind::Primary, move |_, cx| {
                    cx.open_url(address);
                })
                .action("Dismiss", ButtonKind::Ghost, |_, _| {});
        }
        window.push_notification(toast, cx);
    }
}

/// The configuration that runs the executable `built`, built from `cargo`. Tests run in their
/// package's folder, which they are told of as Cargo tells them, and a program in the folder
/// that is open.
fn cargo_config(cargo: &Cargo, built: &Executable, root: &Path) -> LaunchConfig {
    let mut config = LaunchConfig {
        name: cargo.name.clone(),
        program: Some(built.path.display().to_string()),
        args: cargo.args.clone(),
        cwd: Some(root.display().to_string()),
        ..LaunchConfig::default()
    };
    if let Some(package) = built.package_dir.as_ref().filter(|_| cargo.build.tests) {
        config.cwd = Some(package.display().to_string());
        config.env.insert(
            "CARGO_MANIFEST_DIR".to_owned(),
            package.display().to_string(),
        );
    }
    // Lets LLDB show Rust values as Rust does.
    config
        .extra
        .insert("sourceLanguages".to_owned(), serde_json::json!(["rust"]));
    config
}

/// A log that receives the traffic of a connection from its threads.
pub(super) fn traffic_log() -> (LogSink, mpsc::UnboundedReceiver<(Direction, String)>) {
    let (sender, receiver) = mpsc::unbounded();
    let sink: LogSink = Arc::new(move |direction, text| {
        // The window may be gone; nobody reads the traffic then.
        let _ = sender.unbounded_send((direction, text.to_owned()));
    });
    (sink, receiver)
}

/// Finds the first of `kinds` that is installed and starts it.
fn connect(
    kinds: &[AdapterKind],
    configured: Option<&Path>,
    log: LogSink,
) -> Result<(Client, Events, AdapterKind), DapError> {
    let mut missing = Vec::new();
    for kind in kinds {
        match adapter::find(*kind, configured) {
            Ok(Adapter { kind, command }) => {
                let (client, events) = Client::spawn(&command, Some(log))?;
                return Ok((client, events, kind));
            }
            Err(DapError::NotFound(what)) if configured.is_some() => {
                missing.push(format!("`{what}` does not exist."));
            }
            Err(_) => missing.push(kind.install_hint().to_owned()),
        }
    }
    Err(DapError::NotFound(missing.join(" ")))
}

/// How often the Java language server is asked which class to run, a second apart: it answers
/// with nothing until it has read the project, which takes longer on a large one.
const JAVA_ATTEMPTS: u32 = 90;

/// What the Java language server says to a command of the debugger plugin.
fn ask(
    server: &LanguageServer,
    command: &str,
    arguments: Vec<serde_json::Value>,
) -> Result<serde_json::Value, DapError> {
    let command = vireo_lsp::lsp_types::Command {
        title: String::new(),
        command: command.to_owned(),
        arguments: Some(arguments),
    };
    futures::executor::block_on(server.execute_command(command)).map_err(|error| {
        let text = error.to_string();
        if text.contains("delegateCommandHandler") {
            DapError::Config(format!(
                "The Java language server runs without the plugin of the Java debugger. {} \
                 Restart Language Servers after that.",
                AdapterKind::JavaDebug.install_hint()
            ))
        } else {
            DapError::Config(text)
        }
    })
}

/// Asks the Java language server for the class, where its classes are and a debug server, and
/// connects to that: the configuration with all that filled in, and the connection. Waits for
/// the language server, so it belongs in the background.
fn prepare_java(
    server: &LanguageServer,
    root: &Path,
    config: LaunchConfig,
    source: Option<&Path>,
    log: LogSink,
) -> (
    LaunchConfig,
    Result<(Client, Events, AdapterKind), DapError>,
) {
    let connected = (|| {
        let folder =
            vireo_lsp::uri_from_path(root).map_err(|error| DapError::Config(error.to_string()))?;
        let mut class = None;
        for attempt in 0..JAVA_ATTEMPTS {
            let answer = ask(
                server,
                java::RESOLVE_MAIN_CLASS,
                vec![serde_json::json!(folder.as_str())],
            );
            let classes = match answer {
                Ok(answer) => java::main_classes(&answer),
                // A command that is not known is no use asking again.
                Err(error @ DapError::Config(_))
                    if error.to_string().contains("without the plugin") =>
                {
                    return Err(error);
                }
                Err(_) => Vec::new(),
            };
            class = java::pick_main_class(&classes, source, config.main_class())?;
            if class.is_some() {
                break;
            }
            if attempt + 1 < JAVA_ATTEMPTS {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        let class = class.ok_or_else(|| {
            DapError::Config(
                "The Java language server found no class with a main method. It may still be \
                 reading the project: try again in a moment."
                    .to_owned(),
            )
        })?;
        let paths = java::class_paths(&ask(
            server,
            java::RESOLVE_CLASSPATH,
            vec![
                serde_json::json!(class.name),
                serde_json::json!(class.project),
            ],
        )?)?;
        let port = java::session_port(&ask(server, java::START_SESSION, Vec::new())?)?;
        let (client, events) = Client::connect_tcp("127.0.0.1", port, Some(log))?;
        Ok((class, paths, client, events))
    })();
    match connected {
        Ok((class, paths, client, events)) => (
            config.for_java_class(&class, &paths),
            Ok((client, events, AdapterKind::JavaDebug)),
        ),
        Err(error) => (config, Err(error)),
    }
}

/// What to tell the user about an adapter that could not be started.
fn adapter_message(error: &DapError) -> String {
    match error {
        DapError::Config(message) => message.clone(),
        DapError::NotFound(what) => format!(
            "No debug adapter was found for this program. {what} Vireo does not download \
             adapters; \"adapterPath\" in launch.json names one that is not on the PATH."
        ),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::runnable::JsRunner;

    fn runnable(kind: RunnableKind, path: &[&str]) -> Runnable {
        Runnable {
            kind,
            line: 0,
            path: path.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    fn rust(select: Select) -> Setup {
        Setup::Rust {
            package: "demo".to_owned(),
            select,
            module: vec!["util".to_owned()],
        }
    }

    fn cargo(launch: Result<Launch, String>) -> Cargo {
        match launch {
            Ok(Launch::Cargo(cargo)) => *cargo,
            _ => panic!("a cargo launch"),
        }
    }

    #[test]
    fn a_main_function_is_built_and_run_as_it_is() {
        let launch = launch_for(
            &runnable(RunnableKind::Main, &["main"]),
            &rust(Select::Bin("demo".to_owned())),
            Path::new("/p/src/main.rs"),
            Path::new("/p"),
        );

        let cargo = cargo(launch);
        assert_eq!(cargo.name, "main.rs");
        assert!(!cargo.build.tests);
        assert_eq!(cargo.args.len(), 0);
    }

    #[test]
    fn a_test_is_run_alone_with_its_output_kept() {
        let launch = launch_for(
            &runnable(RunnableKind::Test, &["tests", "adds"]),
            &rust(Select::Lib),
            Path::new("/p/src/util.rs"),
            Path::new("/p"),
        );

        let cargo = cargo(launch);
        assert!(cargo.build.tests);
        assert_eq!(cargo.args, ["util::tests::adds", "--exact", "--nocapture"]);
        assert_eq!(cargo.name, "tests::adds (util.rs)");
    }

    #[test]
    fn a_module_of_tests_runs_those_below_it() {
        let launch = launch_for(
            &runnable(RunnableKind::Group, &["tests"]),
            &rust(Select::Lib),
            Path::new("/p/src/util.rs"),
            Path::new("/p"),
        );

        assert_eq!(cargo(launch).args, ["util::tests::", "--nocapture"]);
    }

    #[test]
    fn what_cannot_be_debugged_says_so() {
        let main = runnable(RunnableKind::Main, &["main"]);
        let file = Path::new("/p/src/lib.rs");

        assert!(launch_for(&main, &rust(Select::Lib), file, Path::new("/p")).is_err());
    }

    #[test]
    fn a_go_program_and_a_go_test_are_built_and_run_by_delve_in_their_package() {
        let setup = Setup::Go {
            cwd: PathBuf::from("/p"),
            package: "./internal/math".to_owned(),
        };
        let file = Path::new("/p/internal/math/math.go");
        let config = |launch: Result<Launch, String>| match launch {
            Ok(Launch::Config(config)) => *config,
            _ => panic!("a configuration"),
        };

        let main = config(launch_for(
            &runnable(RunnableKind::Main, &["main"]),
            &setup,
            file,
            Path::new("/p"),
        ));
        let test = config(launch_for(
            &runnable(RunnableKind::Test, &["TestAdd"]),
            &setup,
            file,
            Path::new("/p"),
        ));

        assert_eq!(main.adapter.as_deref(), Some("delve"));
        assert_eq!(main.name, "math.go");
        assert_eq!(
            Path::new(main.program.as_deref().unwrap_or_default()),
            Path::new("/p/internal/math")
        );
        assert_eq!(main.args, Vec::<String>::new());
        assert_eq!(test.extra["mode"], "test");
        assert_eq!(test.name, "TestAdd (math.go)");
        assert_eq!(test.args[2..], ["-test.run", "^(TestAdd)$"]);
        assert_eq!(test.program, main.program);
        // The module's own folder holds the package of its root.
        let root = Setup::Go {
            cwd: PathBuf::from("/p"),
            package: ".".to_owned(),
        };
        let launch = launch_for(
            &runnable(RunnableKind::Main, &["main"]),
            &root,
            Path::new("/p/main.go"),
            Path::new("/p"),
        );
        assert_eq!(
            Path::new(config(launch).program.as_deref().unwrap_or_default()),
            Path::new("/p")
        );
    }

    #[test]
    fn a_python_script_is_launched_through_debugpy() {
        let setup = Setup::Python {
            file: "app/run.py".to_owned(),
        };

        let launch = launch_for(
            &runnable(RunnableKind::Main, &["main"]),
            &setup,
            Path::new("/p/app/run.py"),
            Path::new("/p"),
        );

        let Ok(Launch::Config(config)) = launch else {
            panic!("a configuration");
        };
        assert_eq!(config.adapter.as_deref(), Some("debugpy"));
        assert!(
            config
                .program
                .as_deref()
                .is_some_and(|path| path.ends_with("run.py"))
        );
    }

    #[test]
    fn a_java_or_kotlin_main_is_built_and_debugged_and_its_tests_are_the_explorers() {
        let setup = Setup::Java {
            file: "src/app/Main.kt".to_owned(),
            build: None,
            launcher: true,
        };
        let file = Path::new("/p/src/app/Main.kt");

        let launch = launch_for(
            &runnable(RunnableKind::Main, &["main"]),
            &setup,
            file,
            Path::new("/p"),
        );

        let Ok(Launch::Jvm(jvm)) = launch else {
            panic!("a program of the Java machine");
        };
        assert_eq!(jvm.name, "Main.kt");
        assert!(
            matches!(&jvm.target, jvm::Target::Program { file, config: None } if file.ends_with("Main.kt"))
        );
        let test = launch_for(
            &runnable(RunnableKind::Test, &["adds"]),
            &setup,
            file,
            Path::new("/p"),
        );
        assert!(matches!(test, Err(message) if message.contains("Test Explorer")));
    }

    #[test]
    fn a_program_built_by_cargo_is_launched_with_what_it_needs() {
        let cargo = Cargo {
            build: Build {
                package: "demo".to_owned(),
                select: Select::Bin("demo".to_owned()),
                tests: false,
            },
            name: "main.rs".to_owned(),
            args: vec!["--flag".to_owned()],
            dir: None,
        };
        let built = Executable {
            path: PathBuf::from("/p/target/debug/demo"),
            package_dir: Some(PathBuf::from("/p/demo")),
        };

        let config = cargo_config(&cargo, &built, Path::new("/p"));

        assert_eq!(config.args, ["--flag"]);
        // A program runs in the folder that is open.
        assert_eq!(config.cwd.as_deref(), Some("/p"));
        assert!(config.env.is_empty());
        assert_eq!(config.extra["sourceLanguages"], serde_json::json!(["rust"]));
    }

    #[test]
    fn tests_run_in_the_folder_of_their_package_as_cargo_runs_them() {
        let cargo = Cargo {
            build: Build {
                package: "demo".to_owned(),
                select: Select::Crate("src/lib.rs".to_owned()),
                tests: true,
            },
            name: "adds".to_owned(),
            args: vec!["--nocapture".to_owned()],
            dir: None,
        };
        let built = Executable {
            path: PathBuf::from("/p/target/debug/deps/demo-1"),
            package_dir: Some(PathBuf::from("/p/demo")),
        };

        let config = cargo_config(&cargo, &built, Path::new("/p"));

        assert_eq!(config.cwd.as_deref(), Some("/p/demo"));
        assert_eq!(config.env["CARGO_MANIFEST_DIR"], "/p/demo");
    }

    #[test]
    fn a_python_test_is_debugged_through_pytest_with_its_node_id() {
        let setup = Setup::Python {
            file: "tests/test_math.py".to_owned(),
        };

        let launch = launch_for(
            &runnable(RunnableKind::Test, &["TestMath", "test_adds"]),
            &setup,
            Path::new("/p/tests/test_math.py"),
            Path::new("/p"),
        );

        let Ok(Launch::Config(config)) = launch else {
            panic!("a configuration");
        };
        assert_eq!(config.adapter.as_deref(), Some("debugpy"));
        assert_eq!(config.extra["module"], "pytest");
        assert_eq!(
            config.args.last().map(String::as_str),
            Some("tests/test_math.py::TestMath::test_adds")
        );
        assert_eq!(config.cwd.as_deref(), Some("/p"));
    }

    #[test]
    fn only_the_tools_a_debug_adapter_follows_have_their_javascript_tests_debugged() {
        let setup = |runner| Setup::JavaScript {
            runner,
            cwd: PathBuf::from("/nonexistent/app"),
            file: "src/math.test.ts".to_owned(),
        };
        let test = runnable(RunnableKind::Test, &["math", "adds"]);
        let file = Path::new("/nonexistent/app/src/math.test.ts");
        let root = Path::new("/nonexistent/app");

        // The tool is not installed here, which is what is said, and not that the tool is
        // not followed.
        let missing = launch_for(&test, &setup(Some(JsRunner::Vitest)), file, root);
        assert!(matches!(missing, Err(message) if message.contains("vitest is not installed")));
        // Bun's inspector speaks another protocol than js-debug does.
        for runner in [Some(JsRunner::Bun), None] {
            assert!(launch_for(&test, &setup(runner), file, root).is_err());
        }
        let missing = launch_for(&test, &setup(Some(JsRunner::Playwright)), file, root);
        assert!(
            matches!(missing, Err(message) if message.contains("@playwright/test is not installed"))
        );
        // A program is a script that the adapter starts.
        let main = runnable(RunnableKind::Main, &["main"]);
        let Ok(Launch::Config(config)) = launch_for(&main, &setup(None), file, root) else {
            panic!("a configuration");
        };
        assert_eq!(config.adapter.as_deref(), Some("js-debug"));
        assert!(
            config
                .program
                .is_some_and(|program| program.ends_with("math.test.ts"))
        );
    }

    #[test]
    fn a_test_of_nodes_own_runner_is_run_by_node_under_js_debug_with_no_program() {
        let setup = Setup::JavaScript {
            runner: Some(JsRunner::NodeTest),
            cwd: PathBuf::from("/p"),
            file: "src/math.test.js".to_owned(),
        };
        let test = runnable(RunnableKind::Test, &["math", "adds"]);

        let launch = launch_for(
            &test,
            &setup,
            Path::new("/p/src/math.test.js"),
            Path::new("/p"),
        );

        let Ok(Launch::Config(config)) = launch else {
            panic!("a configuration");
        };
        assert_eq!(config.adapter.as_deref(), Some("js-debug"));
        assert!(config.program.is_none());
        assert_eq!(config.name, "math::adds (math.test.js)");
        assert_eq!(
            config.extra["runtimeArgs"],
            serde_json::json!([
                "--test",
                "--test-reporter=spec",
                "--test-name-pattern=^math adds$",
                "src/math.test.js"
            ])
        );
    }

    #[test]
    fn a_launch_file_names_the_task_to_run_first_the_way_lists_do() {
        use crate::tasks::{MatcherKind, Scope, Source};

        let mut build = Task {
            source: Source::Pnpm,
            name: "build".to_owned(),
            command: "pnpm".to_owned(),
            args: vec!["run".to_owned(), "build".to_owned()],
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::Auto,
            scope: None,
        };

        for wanted in ["pnpm:build", "pnpm: build", "build"] {
            assert!(names_task(&build, wanted), "{wanted}");
        }
        assert!(!names_task(&build, "npm:build"));
        // In a window of several folders the task's own key names its folder as well, which
        // the launch file of that folder leaves out.
        build.scope = Some(Scope {
            name: "app".to_owned(),
            root: PathBuf::from("/app"),
        });
        for wanted in ["pnpm:build@app", "pnpm:build", "build"] {
            assert!(names_task(&build, wanted), "{wanted}");
        }
    }

    #[test]
    fn a_missing_adapter_is_not_downloaded_and_the_message_says_how_to_get_one() {
        let message = adapter_message(&DapError::NotFound("CodeLLDB. Install it.".to_owned()));

        assert!(message.contains("does not download"));
        assert!(message.contains("adapterPath"));
    }
}
