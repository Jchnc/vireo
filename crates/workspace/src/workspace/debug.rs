//! Debugging in the window: breakpoints and launch configurations, the panels that show a
//! session, and the commands that drive it. Starting a session is in `launch`, and what a
//! running one does in `session`.

mod children;
mod explorer;
mod extension;
mod go;
mod jvm;
mod launch;
mod reporting;
mod session;

pub(super) use self::explorer::sessions_for_cases;
pub(super) use self::launch::{Launch, launch_for};
pub(super) use self::reporting::Remaining;

use std::path::{Path, PathBuf};

use vireo_dap::{Breakpoint, Breakpoints, Kind, LaunchConfig, Verification};
use vireo_editor_view::{
    BreakpointChange, BreakpointKind, BreakpointMark, BreakpointState, EditorView,
};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement as _,
    Subscription, Window,
};
use vireo_ui::toast::Toast;

use self::launch::Pending;
use self::session::Session;
use super::Workspace;
use super::tasks::notify;
use crate::actions::{
    AddLaunchConfiguration, AddWatchExpression, ConfigureLaunch, RemoveAllBreakpoints,
    SelectLaunchConfiguration, ShowDebug, ToggleBreakpoint, ToggleDebugConsole,
};
use crate::debug::config;
use crate::debug::model::Phase;
use crate::debug_console::{ConsoleEvent, DebugConsole};
use crate::debug_panel::{BreakpointRow, DebugEvent, DebugPanel};
use crate::quick_input::{QuickInputOptions, QuickItem};

/// What one folder can be debugged with.
struct Launches {
    root: PathBuf,
    /// The entries of its `.vireo/launch.json`.
    configs: Vec<LaunchConfig>,
    /// What can be debugged without a launch file: the programs of a Rust project, and the
    /// classes of Java and Kotlin that have a `main`.
    programs: Vec<Launch>,
}

impl Launches {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            configs: Vec::new(),
            programs: Vec::new(),
        }
    }

    /// What starts the entry called `name`.
    fn find(&self, name: &str) -> Option<Launch> {
        self.configs
            .iter()
            .find(|config| config.name == name)
            .map(|config| Launch::Config(Box::new(config.clone())))
            .or_else(|| {
                self.programs
                    .iter()
                    .find(|program| program.name() == name)
                    .cloned()
            })
    }
}

/// What starting uses: an entry of a folder.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Chosen {
    pub(super) root: PathBuf,
    pub(super) name: String,
}

/// What can be started, with the folder it is of and where it comes from.
struct LaunchItem {
    chosen: Chosen,
    source: &'static str,
}

/// What the window knows of debugging.
pub(super) struct DebugState {
    pub(super) panel: Entity<DebugPanel>,
    pub(super) console: Entity<DebugConsole>,
    _events: [Subscription; 2],
    /// The breakpoints of the folders, which survive sessions.
    breakpoints: Breakpoints,
    /// What each folder can start, in the order of the folders.
    launches: Vec<Launches>,
    /// What starting uses.
    selected: Option<Chosen>,
    session: Option<Session>,
    next_session: u64,
    /// A build or task the session waits for before it starts.
    pending: Option<Pending>,
    /// What was started last, which restarting starts again, and the folder it runs in.
    last: Option<(PathBuf, Launch)>,
    /// The task of a build tool that runs the tests being debugged, which ends with the session.
    test_task: Option<crate::tasks::Task>,
    /// The folder the session that is going on, or the last one, is for.
    running_in: Option<PathBuf>,
    /// The run of the Test Explorer's tests that is being debugged.
    tests: Option<reporting::TestDebug>,
    /// The session whose program ended while its tests were read, which is kept a moment for
    /// the last lines it printed.
    settling: Option<u64>,
}

impl Workspace {
    pub(super) fn new_debug(window: &mut Window, cx: &mut Context<Self>) -> DebugState {
        let panel = cx.new(|cx| DebugPanel::new(window, cx));
        let console = cx.new(|cx| DebugConsole::new(window, cx));
        let panel_events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.handle_debug_event(event, window, cx);
        });
        let console_events = cx.subscribe_in(&console, window, |this, _, event, window, cx| {
            let ConsoleEvent::Evaluate(expression) = event;
            this.debug_repl(expression.clone(), window, cx);
        });
        DebugState {
            panel,
            console,
            _events: [panel_events, console_events],
            breakpoints: Breakpoints::default(),
            launches: Vec::new(),
            selected: None,
            session: None,
            next_session: 0,
            pending: None,
            last: None,
            test_task: None,
            running_in: None,
            tests: None,
            settling: None,
        }
    }

    /// Registers the debugging commands on the workspace's root element.
    pub(super) fn debug_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::show_debug))
            .on_action(cx.listener(Self::start_debugging))
            .on_action(cx.listener(Self::stop_debugging))
            .on_action(cx.listener(Self::restart_debugging))
            .on_action(cx.listener(Self::pause_debugging))
            .on_action(cx.listener(Self::step_over))
            .on_action(cx.listener(Self::step_into))
            .on_action(cx.listener(Self::step_out))
            .on_action(cx.listener(Self::toggle_breakpoint))
            .on_action(cx.listener(Self::remove_all_breakpoints_action))
            .on_action(cx.listener(Self::toggle_debug_console))
            .on_action(cx.listener(Self::configure_launch))
            .on_action(cx.listener(Self::add_launch_configuration))
            .on_action(cx.listener(Self::select_launch_configuration))
            .on_action(cx.listener(Self::add_watch_expression))
    }

    // --- Commands --------------------------------------------------------

    fn show_debug(&mut self, _: &ShowDebug, window: &mut Window, cx: &mut Context<Self>) {
        self.show_debug_view(window, cx);
    }

    fn toggle_breakpoint(&mut self, _: &ToggleBreakpoint, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.active_editor().cloned() {
            editor.update(cx, EditorView::toggle_breakpoint_at_cursor);
        }
    }

    fn remove_all_breakpoints_action(
        &mut self,
        _: &RemoveAllBreakpoints,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.remove_all_breakpoints(cx);
    }

    fn toggle_debug_console(
        &mut self,
        _: &ToggleDebugConsole,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bottom == Some(crate::bottom_tabs::Tab::DebugConsole)
            && self.console_has_focus(window, cx)
        {
            self.close_bottom_panel(&crate::actions::CloseBottomPanel, window, cx);
        } else {
            self.show_debug_console(window, cx);
        }
    }

    fn add_watch_expression(
        &mut self,
        _: &AddWatchExpression,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_debug_view(window, cx);
        self.debug
            .panel
            .update(cx, |panel, cx| panel.begin_watch(window, cx));
    }

    /// Opens `.vireo/launch.json`, creating it with a starting point first when the folder has
    /// none.
    fn configure_launch(
        &mut self,
        _: &ConfigureLaunch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick_root(
            "Select the folder whose launch file to configure",
            window,
            cx,
            |_, root, window, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let created = cx
                        .background_spawn(async move {
                            let path = config::launch_file(&root)?;
                            crate::tasks::config::create_with(&path, config::TEMPLATE)
                                .map_err(|error| error.to_string())?;
                            Ok::<_, String>(path)
                        })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| match created {
                        Ok(path) => this.open_path(path, window, cx),
                        Err(err) => window.push_notification(
                            Toast::error(err).title("The launch file could not be made"),
                            cx,
                        ),
                    });
                })
                .detach();
            },
        );
    }

    /// Asks for a starting point, and adds it to the launch file of a folder, creating the file
    /// first when the folder has none; then shows the file, to be finished.
    fn add_launch_configuration(
        &mut self,
        _: &AddLaunchConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pick_root(
            "Select the folder to add a launch configuration to",
            window,
            cx,
            |this, root, window, cx| {
                // The starting points of Vireo's own adapters, then those of extensions.
                let mut templates: Vec<(String, String, String)> = config::TEMPLATES
                    .iter()
                    .map(|template| {
                        (
                            template.label.to_owned(),
                            template.detail.to_owned(),
                            template.text.to_owned(),
                        )
                    })
                    .collect();
                templates.extend(config::extension_templates(&crate::extensions::debuggers(
                    cx,
                )));
                let items: Vec<QuickItem> = templates
                    .iter()
                    .map(|(label, detail, _)| QuickItem {
                        label: label.clone().into(),
                        detail: detail.clone().into(),
                        ..QuickItem::default()
                    })
                    .collect();
                let options = QuickInputOptions {
                    title: Some("Add launch configuration".into()),
                    placeholder: "Pick what to start from".into(),
                    items,
                    ..QuickInputOptions::default()
                };
                this.show_quick_input(options, window, cx, move |_, _, item, _, window, cx| {
                    if let Some((_, _, text)) = item.and_then(|at| templates.get(at)) {
                        Self::write_launch_template(&root, text.clone(), window, cx);
                    }
                });
            },
        );
    }

    /// Adds the starting point `text` to the launch file of `root` and opens the file.
    fn write_launch_template(
        root: &Path,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = root.to_path_buf();
        let root = root.to_path_buf();
        cx.spawn_in(window, async move |this, cx| {
            let written = cx
                .background_spawn(async move {
                    let target = config::launch_file(&root)?;
                    crate::tasks::config::create_with(&target, config::TEMPLATE)
                        .map_err(|error| error.to_string())?;
                    let old =
                        std::fs::read_to_string(&target).map_err(|error| error.to_string())?;
                    let text =
                        config::fit_template(&text, crate::tasks::detect::script_runner(&root));
                    let new = config::add_configuration(&old, &text)?;
                    std::fs::write(&target, new).map_err(|error| error.to_string())?;
                    Ok::<_, String>(target)
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match written {
                Ok(path) => {
                    // What was written is in the list at once, without waiting for a save.
                    Self::read_launch_file(folder, cx);
                    this.open_path(path, window, cx);
                }
                Err(reason) => window.push_notification(
                    Toast::error(reason).title("The launch configuration could not be added"),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Asks which launch configuration starting uses.
    fn select_launch_configuration(
        &mut self,
        _: &SelectLaunchConfiguration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.launch_items();
        if items.is_empty() {
            notify(
                window,
                cx,
                "No launch configurations yet. Configure Launch adds some; a Rust project can \
                 also be debugged from the Debug command of the play buttons.",
            );
            return;
        }
        let several = self.has_several_folders();
        let quick: Vec<QuickItem> = items
            .iter()
            .map(|item| QuickItem {
                label: item.chosen.name.clone().into(),
                detail: if several {
                    format!(
                        "{} \u{b7} {}",
                        self.folder_label(&item.chosen.root),
                        item.source
                    )
                } else {
                    item.source.to_owned()
                }
                .into(),
                ..QuickItem::default()
            })
            .collect();
        let highlighted = self
            .debug
            .selected
            .as_ref()
            .and_then(|chosen| items.iter().position(|item| &item.chosen == chosen));
        let options = QuickInputOptions {
            title: Some("Launch configuration".into()),
            placeholder: "Pick what to debug".into(),
            items: quick,
            highlighted,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, _, cx| {
            if let Some(item) = item.and_then(|at| items.get(at)) {
                this.debug.selected = Some(item.chosen.clone());
                this.sync_debug_panel(cx);
            }
        });
    }

    /// What can be started, with where each comes from, folder by folder.
    fn launch_items(&self) -> Vec<LaunchItem> {
        let item = |root: &Path, name: String, source: &'static str| LaunchItem {
            chosen: Chosen {
                root: root.to_path_buf(),
                name,
            },
            source,
        };
        self.debug
            .launches
            .iter()
            .flat_map(|launches| {
                let file = launches
                    .configs
                    .iter()
                    .map(|config| item(&launches.root, config.name.clone(), "launch.json"));
                let programs = launches
                    .programs
                    .iter()
                    .map(|launch| item(&launches.root, launch.name(), launch.source()));
                file.chain(programs)
            })
            .collect()
    }

    /// What starting uses: what was picked while it is still there, else the first entry of the
    /// first folder that has one.
    pub(super) fn chosen_launch(&self) -> Option<Chosen> {
        let items = self.launch_items();
        self.debug
            .selected
            .clone()
            .filter(|chosen| items.iter().any(|item| &item.chosen == chosen))
            .or_else(|| items.into_iter().next().map(|item| item.chosen))
    }

    /// What the folder `root` is called, for what names an entry of it.
    fn folder_label(&self, root: &Path) -> String {
        self.folder_names()
            .into_iter()
            .zip(&self.projects)
            .find(|(_, project)| project.root == root)
            .map_or_else(String::new, |(name, _)| name)
    }

    // --- Views -----------------------------------------------------------

    /// Shows the Run and Debug view in the sidebar.
    pub(super) fn show_debug_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar_view(super::sidebar::SidebarView::Debug, window, cx);
    }

    /// Shows the Debug Console in the bottom panel, with the focus in its input.
    pub(super) fn show_debug_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.bottom = Some(crate::bottom_tabs::Tab::DebugConsole);
        self.focus_bottom(window, cx);
        cx.notify();
    }

    fn console_has_focus(&self, window: &Window, cx: &Context<Self>) -> bool {
        use vireo_ui::gpui::Focusable as _;
        self.debug
            .console
            .focus_handle(cx)
            .contains_focused(window, cx)
    }

    /// Hands the panel what it shows of the folders: the configuration chosen, the breakpoints.
    pub(super) fn sync_debug_panel(&mut self, cx: &mut Context<Self>) {
        let label = self.chosen_launch().map(|chosen| {
            if self.has_several_folders() {
                format!("{} \u{b7} {}", self.folder_label(&chosen.root), chosen.name)
            } else {
                chosen.name
            }
        });
        let rows = BreakpointRow::of(&self.debug.breakpoints);
        let root = self.project_root().map(Path::to_path_buf);
        self.debug.panel.update(cx, |panel, cx| {
            panel.set_root(root, cx);
            panel.set_config(label, cx);
            panel.set_breakpoints(rows, cx);
        });
    }

    /// Trust was withdrawn from the folders `restricted`: a session that runs in one of them
    /// ends, since Restricted Mode does not let a folder's program run.
    pub(super) fn end_debug_in(&mut self, restricted: &[PathBuf], cx: &mut Context<Self>) {
        if is_running_in(self.debug.running_in.as_deref(), restricted)
            && (self.debug.session.is_some() || self.debug.pending.is_some())
        {
            self.end_debug_session(true, cx);
        }
    }

    /// The folders were opened, closed or replaced: the breakpoints and launch configurations
    /// are those of the folders there are now, and a session of a folder that left ends.
    pub(super) fn reset_debug(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .projects
            .iter()
            .map(|project| project.root.clone())
            .filter(|root| !vireo_remote::is_remote_path(root))
            .collect();
        if self
            .debug
            .running_in
            .as_ref()
            .is_some_and(|root| !roots.contains(root))
        {
            self.end_debug_session(false, cx);
            self.debug.pending = None;
            self.debug.last = None;
        }
        // The folders that were there keep their breakpoints, and those that come bring theirs.
        self.debug
            .breakpoints
            .retain_files(|file| roots.iter().any(|root| file.starts_with(root)));
        let mut known = std::mem::take(&mut self.debug.launches);
        for root in &roots {
            let launches =
                if let Some(at) = known.iter().position(|launches| &launches.root == root) {
                    known.swap_remove(at)
                } else {
                    let remembered = self.remembered_breakpoints(root);
                    self.debug.breakpoints.absorb(remembered);
                    Launches::new(root.clone())
                };
            self.debug.launches.push(launches);
        }
        self.sync_breakpoint_marks(cx);
        self.sync_debug_panel(cx);
        for root in roots {
            Self::read_launch_file(root, cx);
        }
    }

    /// Reads `.vireo/launch.json` and the programs of a Cargo project in the background. The
    /// binaries of a Cargo project take asking cargo, which waits until the folder is trusted.
    pub(super) fn read_launch_file(root: PathBuf, cx: &mut Context<Self>) {
        let trusted = crate::trust::standing(cx, &root).is_trusted();
        cx.spawn(async move |this, cx| {
            let at = root.clone();
            let (text, programs) = cx
                .background_spawn(async move {
                    let text = std::fs::read_to_string(
                        at.join(crate::tasks::config::DIR).join(config::FILE),
                    )
                    .ok();
                    (text, launch::programs_of(&at, trusted))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                // The folder was taken out meanwhile.
                let Some(launches) = this
                    .debug
                    .launches
                    .iter_mut()
                    .find(|launches| launches.root == root)
                else {
                    return;
                };
                let extension_adapters: Vec<String> = crate::extensions::debuggers(cx)
                    .into_iter()
                    .map(|spec| spec.debugger.kind)
                    .collect();
                let parsed = text
                    .as_deref()
                    .map(|text| config::parse_with(text, &extension_adapters))
                    .unwrap_or_default();
                for problem in &parsed.problems {
                    tracing::warn!(problem = %problem.located(), "launch.json");
                }
                launches.configs = parsed.configs;
                launches.programs = programs;
                if !trusted {
                    this.programs_unread(&root);
                }
                this.sync_debug_panel(cx);
            });
        })
        .detach();
    }

    /// The debuggers of extensions changed: the launch files are read again, as what they may
    /// name has changed.
    pub(super) fn reread_launch_files(&mut self, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = self
            .debug
            .launches
            .iter()
            .map(|launches| launches.root.clone())
            .collect();
        for root in roots {
            Self::read_launch_file(root, cx);
        }
    }

    /// A file was saved: the launch file of its folder is read again.
    pub(super) fn debug_file_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(root) = self.root_for(path).map(Path::to_path_buf) else {
            return;
        };
        if path == root.join(crate::tasks::config::DIR).join(config::FILE) {
            Self::read_launch_file(root, cx);
        }
    }

    // --- The panel and the console ---------------------------------------

    fn handle_debug_event(
        &mut self,
        event: &DebugEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DebugEvent::Start => self.start_or_continue(window, cx),
            DebugEvent::Stop => self.end_debug_session(true, cx),
            DebugEvent::PickConfig => {
                self.select_launch_configuration(&SelectLaunchConfiguration, window, cx);
            }
            DebugEvent::EditLaunch => self.configure_launch(&ConfigureLaunch, window, cx),
            DebugEvent::AddLaunch => {
                self.add_launch_configuration(&AddLaunchConfiguration, window, cx);
            }
            DebugEvent::Variables(reference) => self.debug_read_variables(*reference, cx),
            DebugEvent::SelectFrame { thread, frame } => {
                self.debug_select_frame(*thread, *frame, window, cx);
            }
            DebugEvent::SelectThread(thread) => self.debug_select_thread(*thread, window, cx),
            DebugEvent::SelectTarget(target) => self.debug_select_target(*target, window, cx),
            DebugEvent::EditVariable {
                parent,
                name,
                value,
            } => self.debug_set_variable(*parent, name.clone(), value.clone(), window, cx),
            DebugEvent::AddWatch(expression) => self.debug_add_watch(expression.clone(), cx),
            DebugEvent::ReadWatches => self.debug_evaluate_watches(cx),
            DebugEvent::RemoveWatch(at) => {
                self.debug
                    .panel
                    .update(cx, |panel, cx| panel.remove_watch(*at, cx));
            }
            DebugEvent::Open(place) => {
                let (line, column) = (u32::try_from(place.line), u32::try_from(place.column));
                self.open_file_at(&place.path, line.ok(), column.ok(), window, cx);
            }
            DebugEvent::RemoveBreakpoint { path, line } => {
                self.debug.breakpoints.remove(path, *line);
                self.breakpoints_changed(path, cx);
            }
            DebugEvent::EnableBreakpoint {
                path,
                line,
                enabled,
            } => {
                self.debug.breakpoints.set_enabled(path, *line, *enabled);
                self.breakpoints_changed(path, cx);
            }
            DebugEvent::ToggleException(filter) => self.toggle_exception_filter(filter, cx),
            DebugEvent::RemoveAllBreakpoints => self.remove_all_breakpoints(cx),
            DebugEvent::EnableAllBreakpoints(enabled) => {
                self.debug.breakpoints.set_all_enabled(*enabled);
                let files: Vec<PathBuf> = self
                    .debug
                    .breakpoints
                    .files()
                    .map(Path::to_path_buf)
                    .collect();
                for file in files {
                    self.breakpoints_changed(&file, cx);
                }
            }
        }
    }

    // --- Breakpoints -----------------------------------------------------

    /// The editor asked to change the breakpoint on its 0-based `line`.
    pub(super) fn breakpoint_requested(
        &mut self,
        editor: &Entity<EditorView>,
        line: usize,
        change: BreakpointChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            notify(window, cx, "Save the file to put breakpoints in it.");
            return;
        };
        let line = line + 1;
        let known = self
            .debug
            .breakpoints
            .at(&path, line)
            .map(|entry| entry.breakpoint.clone());
        match change {
            BreakpointChange::Toggle => {
                self.debug.breakpoints.toggle(&path, line);
            }
            BreakpointChange::SetEnabled(enabled) => {
                self.debug.breakpoints.set_enabled(&path, line, enabled);
            }
            BreakpointChange::EditCondition => {
                let current = known.and_then(|breakpoint| breakpoint.condition);
                self.ask_breakpoint_text(&path, line, Field::Condition, current, window, cx);
                return;
            }
            BreakpointChange::EditHitCount => {
                let current = known.and_then(|breakpoint| breakpoint.hit_condition);
                self.ask_breakpoint_text(&path, line, Field::HitCount, current, window, cx);
                return;
            }
            BreakpointChange::EditLogMessage => {
                let current = known.and_then(|breakpoint| breakpoint.log_message);
                self.ask_breakpoint_text(&path, line, Field::LogMessage, current, window, cx);
                return;
            }
        }
        self.breakpoints_changed(&path, cx);
    }

    /// Asks for the condition, hit count or message of the breakpoint on `line` of `path`
    /// (counted from one), which is made when there is none. An empty answer clears it.
    fn ask_breakpoint_text(
        &mut self,
        path: &Path,
        line: usize,
        field: Field,
        current: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (title, placeholder) = field.prompt();
        let options = QuickInputOptions {
            title: Some(format!("{title} \u{2014} line {line}").into()),
            placeholder: placeholder.into(),
            initial: current.unwrap_or_default(),
            ..QuickInputOptions::default()
        };
        let path = path.to_path_buf();
        self.show_quick_input(options, window, cx, move |this, text, _, _, _, cx| {
            let text = text.trim();
            let mut breakpoint = this
                .debug
                .breakpoints
                .at(&path, line)
                .map_or_else(|| Breakpoint::new(line), |entry| entry.breakpoint.clone());
            let value = (!text.is_empty()).then(|| text.to_owned());
            match field {
                Field::Condition => breakpoint.condition = value,
                Field::HitCount => breakpoint.hit_condition = value,
                Field::LogMessage => breakpoint.log_message = value,
            }
            this.debug.breakpoints.set(&path, breakpoint);
            this.breakpoints_changed(&path, cx);
        });
    }

    fn remove_all_breakpoints(&mut self, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = self
            .debug
            .breakpoints
            .files()
            .map(Path::to_path_buf)
            .collect();
        self.debug.breakpoints.clear();
        for file in files {
            self.breakpoints_changed(&file, cx);
        }
    }

    /// The breakpoints of `path` changed: the editors, the panel, the adapter and the saved
    /// state all learn it.
    pub(super) fn breakpoints_changed(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.sync_breakpoint_marks(cx);
        self.sync_debug_panel(cx);
        self.send_breakpoints(path, cx);
        // Each folder keeps the breakpoints of its own files.
        let kept: Vec<(PathBuf, Breakpoints)> = self
            .debug
            .launches
            .iter()
            .map(|launches| {
                (
                    launches.root.clone(),
                    self.debug.breakpoints.within(&launches.root),
                )
            })
            .collect();
        for (root, breakpoints) in kept {
            self.remember_breakpoints(&root, &breakpoints, cx);
        }
    }

    /// The pointer rests on the text at `offset`: shows what the program holds there while it
    /// is stopped, and what the language server knows otherwise.
    pub(super) fn hover_requested(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.debug_hover(editor, offset, window, cx) {
            self.lsp_hover(editor, offset, window, cx);
        }
    }

    /// The toolbar that floats over the editors while a program is debugged.
    pub(super) fn render_debug_toolbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let phase = self.debug.phase();
        if !phase.is_active() {
            return None;
        }
        let left = super::sidebar::rail::width(cx)
            + if self.sidebar.visible {
                self.sidebar_width(window, cx).as_f32()
            } else {
                0.0
            };
        // Under the tabs and the breadcrumbs, which the toolbar leaves readable.
        let top = super::TITLE_BAR_HEIGHT + crate::tab_bar::height(cx) + BREADCRUMBS_HEIGHT + 8.0;
        let target = self.debug_target_name();
        let room =
            window.viewport_size().width.as_f32() / vireo_ui::zoom::zoomed(1.0).as_f32() - left;
        Some(
            crate::debug_toolbar::toolbar(phase, target.as_deref(), (left, top), room, cx)
                .into_any_element(),
        )
    }

    /// Shows the breakpoints in every editor.
    pub(super) fn sync_breakpoint_marks(&self, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.hosts().cloned().collect();
        for editor in &editors {
            self.apply_breakpoint_marks(editor, cx);
        }
    }

    /// Shows the breakpoints of the file of `editor`, and where the program is stopped in it.
    pub(super) fn apply_breakpoint_marks(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let marks = marks_of(&self.debug.breakpoints, &path);
        let execution = self.execution_mark(&path);
        editor.update(cx, |view, cx| {
            view.set_breakpoints(marks, cx);
            view.set_execution(execution, cx);
        });
    }

    /// An editor's text changed: the breakpoints it shows moved with it, and so do those kept.
    pub(super) fn follow_breakpoints(
        &mut self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) {
        let shifts = editor.read(cx).breakpoint_moves();
        if shifts.iter().all(|(line, now)| *now == Some(*line)) {
            return;
        }
        let Some(path) = editor.read(cx).path().map(Path::to_path_buf) else {
            return;
        };
        let moved = self.debug.breakpoints.retarget(&path, |line| {
            shifts
                .iter()
                .find(|(was, _)| was + 1 == line)
                .and_then(|(_, now)| *now)
                .map(|now| now + 1)
        });
        if moved {
            self.breakpoints_changed(&path, cx);
        }
    }
}

/// About how tall the breadcrumbs are, under the tabs.
const BREADCRUMBS_HEIGHT: f32 = 24.0;

/// What a breakpoint's prompt changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Condition,
    HitCount,
    LogMessage,
}

impl Field {
    /// The title of the prompt and what its field asks for.
    fn prompt(self) -> (&'static str, &'static str) {
        match self {
            Self::Condition => (
                "Stop only when this is true",
                "An expression, such as i > 10. Empty for no condition",
            ),
            Self::HitCount => (
                "Stop after this many hits",
                "A count, such as 5, or a test, such as >5 or %2. Empty for none",
            ),
            Self::LogMessage => (
                "Log a message instead of stopping",
                "Text, with {expressions} in braces. Empty for a plain breakpoint",
            ),
        }
    }
}

/// How the editor draws the breakpoints of `path`.
/// Whether the folder `running_in` is one of `folders`.
fn is_running_in(running_in: Option<&Path>, folders: &[PathBuf]) -> bool {
    running_in.is_some_and(|root| folders.iter().any(|folder| folder == root))
}

fn marks_of(breakpoints: &Breakpoints, path: &Path) -> Vec<BreakpointMark> {
    breakpoints
        .of(path)
        .iter()
        .map(|entry| {
            let breakpoint = &entry.breakpoint;
            let state = match (&entry.verification, breakpoint.enabled) {
                (_, false) => BreakpointState::Disabled,
                (Verification::Unverified(_), true) => BreakpointState::Unverified,
                _ => BreakpointState::Active,
            };
            let note = match (&entry.verification, breakpoint.kind()) {
                (Verification::Unverified(Some(why)), _) if breakpoint.enabled => Some(why.clone()),
                (_, Kind::Log) => breakpoint.log_message.clone(),
                (_, Kind::Conditional) => breakpoint.condition.clone().or_else(|| {
                    breakpoint
                        .hit_condition
                        .as_ref()
                        .map(|hits| format!("hit {hits}"))
                }),
                (_, Kind::Stop) => None,
            };
            BreakpointMark {
                line: breakpoint.line - 1,
                kind: match breakpoint.kind() {
                    Kind::Stop => BreakpointKind::Stop,
                    Kind::Conditional => BreakpointKind::Conditional,
                    Kind::Log => BreakpointKind::Log,
                },
                state,
                note,
            }
        })
        .collect()
}

impl DebugState {
    /// How far the session has come.
    pub(super) fn phase(&self) -> Phase {
        self.session.as_ref().map_or_else(
            || {
                if self.pending.is_some() {
                    Phase::Starting
                } else {
                    Phase::Idle
                }
            },
            Session::phase,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_ends_with_the_trust_of_the_folder_it_runs_in() {
        let (kept, withdrawn) = (
            PathBuf::from("/work/kept"),
            PathBuf::from("/work/withdrawn"),
        );
        let restricted = [withdrawn.clone()];
        assert!(is_running_in(Some(&withdrawn), &restricted));
        assert!(!is_running_in(Some(&kept), &restricted));
        assert!(!is_running_in(None, &restricted));
    }

    fn config(name: &str) -> LaunchConfig {
        LaunchConfig {
            name: name.to_owned(),
            ..LaunchConfig::default()
        }
    }

    #[test]
    fn a_folder_starts_the_entries_of_its_own_launch_file() {
        let mut api = Launches::new(PathBuf::from("/work/api"));
        api.configs = vec![config("Serve"), config("Migrate")];

        assert!(
            matches!(api.find("Migrate"), Some(Launch::Config(found)) if found.name == "Migrate")
        );
        assert!(api.find("Debug web").is_none());
    }
}
