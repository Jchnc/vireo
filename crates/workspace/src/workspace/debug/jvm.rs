//! Starting a session of Java or Kotlin: finding the JDK and the build tool, building, asking
//! the tool for the libraries, and for tests, making the build tool wait for the debugger.
//!
//! The debugger itself is `vireo_jvm`'s adapter; this is what the window does before it is
//! started, and what it says when something is missing.

use std::path::{Path, PathBuf};

use serde_json::json;
use vireo_dap::{AdapterKind, LaunchConfig, RequestKind};
use vireo_jvm::build::Command;
use vireo_jvm::classpath;
use vireo_jvm::jdk::Jdk;
use vireo_jvm::mains;
use vireo_jvm::plan::{self, Plan, Problem, Ready, Request};
use vireo_ui::gpui::{AppContext as _, Context, Window};

use super::launch::Launch;
use crate::tasks::matcher::MatcherKind;
use crate::tasks::{Source, Task};
use crate::workspace::Workspace;

/// What to debug of Java or Kotlin.
#[derive(Clone)]
pub(in crate::workspace) struct Jvm {
    /// What the list and the session call it.
    pub name: String,
    pub target: Target,
}

/// The program of a source file, or tests.
#[derive(Clone)]
pub(in crate::workspace) enum Target {
    /// The program of a source file, built first. A configuration of the launch file brings
    /// its own arguments and environment.
    Program {
        file: PathBuf,
        config: Option<Box<LaunchConfig>>,
    },
    /// Tests, which a build tool runs; the task is the one that runs them.
    Tests { task: Task, dir: PathBuf },
}

impl Jvm {
    /// The program of the file `file`.
    pub(in crate::workspace) fn program(name: String, file: PathBuf) -> Launch {
        Launch::Jvm(Box::new(Self {
            name,
            target: Target::Program { file, config: None },
        }))
    }
}

/// The programs of the Java and Kotlin sources of the project at `root`, one for each class
/// that has a `main`. Reads the sources, so it belongs in the background.
pub(in crate::workspace) fn programs_of(root: &Path) -> Vec<Launch> {
    mains::find_mains(root)
        .into_iter()
        .map(|main| {
            let name = format!("Debug {}", main.class);
            Launch::Jvm(Box::new(Jvm {
                name,
                target: Target::Program {
                    file: main.file,
                    config: Some(Box::new(LaunchConfig {
                        adapter: Some(AdapterKind::Jvm.id().to_owned()),
                        extra: serde_json::Map::from_iter([(
                            "mainClass".to_owned(),
                            json!(main.class),
                        )]),
                        ..LaunchConfig::default()
                    })),
                },
            }))
        })
        .collect()
}

/// Whether the entry of a launch file is one the editor fills in: a Java or Kotlin program
/// that does not say where its classes are, which the build tool says.
fn needs_resolving(config: &LaunchConfig) -> bool {
    config
        .adapters()
        .is_ok_and(|kinds| kinds == [AdapterKind::Jvm])
        && config.request == RequestKind::Launch
        && !config.extra.contains_key("classPaths")
        && !config.extra.contains_key("classpath")
}

/// The Java program that an entry of the launch file stands for, when the editor fills it in.
pub(in crate::workspace) fn from_config(config: &LaunchConfig, root: &Path) -> Option<Jvm> {
    if !needs_resolving(config) {
        return None;
    }
    let resolved = config.clone().resolved(root);
    let file = resolved
        .program
        .as_deref()
        .map(|program| root.join(program))
        .filter(|file| file.is_file())
        .or_else(|| {
            // Only the class is named: its file is looked for.
            let class = config.main_class()?;
            mains::find_mains(root)
                .into_iter()
                .find(|main| main.class == class)
                .map(|main| main.file)
        })?;
    Some(Jvm {
        name: config.name.clone(),
        target: Target::Program {
            file,
            config: Some(Box::new(resolved)),
        },
    })
}

/// The task that builds `command`, as the user sees it run: named after the program that
/// builds, for the commands of one build, Kotlin's and then Java's, must not share a name.
fn build_task(label: &str, command: &Command, jdk: &Jdk) -> Task {
    let tool = command
        .program
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    Task {
        source: Source::Run,
        name: format!("build ({label} · {tool})"),
        command: command.program.display().to_string(),
        args: command.args.clone(),
        cwd: Some(command.cwd.clone()),
        env: vec![("JAVA_HOME".to_owned(), jdk.home.display().to_string())],
        group: None,
        default: false,
        matcher: MatcherKind::Generic,
        scope: None,
    }
}

/// A port nothing listens on, for the program a build tool starts to wait on.
fn free_port() -> Option<u16> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).ok()?;
    listener.local_addr().ok().map(|address| address.port())
}

/// `task`, which runs tests, made to wait for a debugger on `port`: Maven's test plugin takes
/// the options of the machine, and Gradle a script that tells its test tasks.
fn waiting_for_debugger(mut task: Task, port: u16, jdk: &Jdk, dir: &Path) -> Result<Task, String> {
    let gradle = vireo_jvm::build::Tool::in_files(|name| dir.join(name).is_file())
        == Some(vireo_jvm::build::Tool::Gradle);
    if gradle {
        let folder = crate::jvm_cache_dir().map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
        let script = folder.join(format!("debug-{port}.gradle"));
        std::fs::write(&script, classpath::gradle_debug_script(port))
            .map_err(|error| error.to_string())?;
        task.args
            .splice(0..0, ["-I".to_owned(), script.display().to_string()]);
    } else {
        task.args.push(format!(
            "-Dmaven.surefire.debug=-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}"
        ));
    }
    task.env
        .push(("JAVA_HOME".to_owned(), jdk.home.display().to_string()));
    task.cwd.get_or_insert_with(|| dir.to_path_buf());
    Ok(task)
}

/// The configuration that attaches to the tests waiting on `port`.
fn attach_config(name: &str, port: u16, dir: &Path) -> LaunchConfig {
    let mut config = LaunchConfig {
        name: name.to_owned(),
        adapter: Some(AdapterKind::Jvm.id().to_owned()),
        request: RequestKind::Attach,
        port: Some(port),
        ..LaunchConfig::default()
    };
    config.extra.insert("projectRoot".to_owned(), json!(dir));
    // The build comes first, and may download what it needs.
    config.extra.insert("timeout".to_owned(), json!(900_000));
    config
}

/// The configuration that runs what `ready` says, with what the entry of the launch file adds.
fn launch_config(jvm: &Jvm, ready: &Ready, working_dir: &Path) -> LaunchConfig {
    let mut config = match &jvm.target {
        Target::Program {
            config: Some(config),
            ..
        } => (**config).clone(),
        _ => LaunchConfig::default(),
    };
    config.name.clone_from(&jvm.name);
    config.adapter = Some(AdapterKind::Jvm.id().to_owned());
    config
        .cwd
        .get_or_insert_with(|| working_dir.display().to_string());
    let mut class_path = ready.class_path.clone();
    if let Some(known) = config
        .extra
        .get("classPaths")
        .and_then(|known| known.as_array())
    {
        class_path.extend(
            known
                .iter()
                .filter_map(|path| path.as_str().map(str::to_owned)),
        );
    }
    let extra = &mut config.extra;
    extra.insert("mainClass".to_owned(), json!(ready.main_class));
    extra.insert("classPaths".to_owned(), json!(class_path));
    extra.insert("sourcePaths".to_owned(), json!(ready.source_paths));
    extra.insert("projectRoot".to_owned(), json!(ready.project_root));
    extra
        .entry("javaHome")
        .or_insert_with(|| json!(ready.java_home));
    config
}

impl Workspace {
    /// Starts the session of `jvm`: the JDK and the tools are looked for in the background,
    /// then what builds the program runs as a task, and then the debugger starts.
    pub(super) fn begin_jvm(
        &mut self,
        jvm: &Jvm,
        root: &Path,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match &jvm.target {
            Target::Program { file, config } => {
                let (file, root, jvm) = (file.clone(), root.to_path_buf(), jvm.clone());
                let class = config
                    .as_ref()
                    .and_then(|config| config.main_class().map(str::to_owned));
                let java_home = config
                    .as_ref()
                    .and_then(|config| config.extra.get("javaHome")?.as_str().map(PathBuf::from));
                cx.spawn_in(window, async move |this, cx| {
                    let prepared = cx
                        .background_spawn(async move {
                            let cache = crate::jvm_cache_dir()
                                .map_err(|error| Problem::Other(error.to_string()))?;
                            plan::prepare(&Request {
                                file: &file,
                                root: &root,
                                class: class.as_deref(),
                                java_home: java_home.as_deref(),
                                cache: &cache,
                            })
                        })
                        .await;
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.jvm_prepared(id, &jvm, prepared, window, cx);
                    });
                })
                .detach();
            }
            Target::Tests { task, dir } => self.begin_jvm_tests(jvm, task, dir, id, window, cx),
        }
    }

    /// What the program needs was worked out, or something is missing.
    fn jvm_prepared(
        &mut self,
        id: u64,
        jvm: &Jvm,
        prepared: Result<Plan, Problem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let waiting = self
            .debug
            .pending
            .as_ref()
            .is_some_and(|pending| pending.id == id);
        if !waiting {
            return;
        }
        let plan = match prepared {
            Ok(plan) => plan,
            Err(problem) => {
                self.jvm_problem(id, &problem, window, cx);
                return;
            }
        };
        self.jvm_build_next(id, jvm, plan, window, cx);
    }

    /// Runs the next command of the build of `plan` as a task, or starts the debugger when the
    /// build is done.
    pub(super) fn jvm_build_next(
        &mut self,
        id: u64,
        jvm: &Jvm,
        mut plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(build) = plan.next_build() else {
            Self::jvm_finish(id, jvm, plan, window, cx);
            return;
        };
        let task = build_task(&jvm.name, &build, &plan.jdk);
        if let Some(pending) = self.debug.pending.as_mut() {
            pending.task = Some(task.key());
            pending.plan = Some(plan);
        }
        self.start_task(task, window, cx);
    }

    /// The build succeeded: the libraries are asked of the tool, and the debugger starts.
    pub(super) fn jvm_finish(
        id: u64,
        jvm: &Jvm,
        plan: Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let jvm = jvm.clone();
        cx.spawn_in(window, async move |this, cx| {
            let working_dir = plan.working_dir().to_path_buf();
            let ready = cx.background_spawn(async move { plan.finish() }).await;
            let _ = this.update_in(cx, |this, window, cx| match ready {
                Ok(ready) => {
                    let config = launch_config(&jvm, &ready, &working_dir);
                    this.connect_adapter(config, id, window, cx);
                }
                Err(reason) => this.debug_failed(id, &reason, window, cx),
            });
        })
        .detach();
    }

    /// Tests: the build tool that runs them is made to wait for the debugger, and the debugger
    /// attaches to it once it is up, which is after the build.
    fn begin_jvm_tests(
        &mut self,
        jvm: &Jvm,
        task: &Task,
        dir: &Path,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tools = match plan::test_tools(dir, None) {
            Ok(tools) => tools,
            Err(problem) => {
                self.jvm_problem(id, &problem, window, cx);
                return;
            }
        };
        let Some(port) = free_port() else {
            self.debug_failed(id, "No port is free for the debugger.", window, cx);
            return;
        };
        let task = match waiting_for_debugger(task.clone(), port, &tools.jdk, dir) {
            Ok(task) => task,
            Err(reason) => {
                self.debug_failed(id, &reason, window, cx);
                return;
            }
        };
        // The tests ending before the debugger joined, as a failed build does, ends the session.
        if let Some(pending) = self.debug.pending.as_mut() {
            pending.task = Some(task.key());
        }
        self.debug.test_task = Some(task.clone());
        self.start_task(task, window, cx);
        self.connect_adapter(attach_config(&jvm.name, port, dir), id, window, cx);
    }

    /// Says what is missing and how to get it, in a toast with the button that goes there.
    pub(super) fn jvm_problem(
        &mut self,
        id: u64,
        problem: &Problem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let advice = problem.advice();
        self.debug_failed_with(id, &advice.title, &advice.body, advice.fix, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jdk() -> Jdk {
        Jdk {
            home: PathBuf::from("/jdk"),
            major: Some(25),
        }
    }

    fn task(command: &str, args: &[&str]) -> Task {
        Task {
            source: Source::Test,
            name: "tests".to_owned(),
            command: command.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            cwd: None,
            env: Vec::new(),
            group: None,
            default: false,
            matcher: MatcherKind::None,
            scope: None,
        }
    }

    #[test]
    fn maven_is_told_to_wait_for_the_debugger_with_the_option_of_its_test_plugin() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("pom.xml"), "").expect("a pom");
        let waiting = waiting_for_debugger(task("mvn", &["test"]), 5005, &jdk(), folder.path())
            .expect("a task");
        assert!(
            waiting.args.iter().any(
                |arg| arg.starts_with("-Dmaven.surefire.debug=-agentlib:jdwp")
                    && arg.ends_with("address=127.0.0.1:5005")
            ),
            "{:?}",
            waiting.args
        );
        assert!(
            waiting
                .env
                .contains(&("JAVA_HOME".to_owned(), "/jdk".to_owned()))
        );
        assert_eq!(waiting.cwd.as_deref(), Some(folder.path()));
    }

    #[test]
    fn gradle_is_given_a_script_that_makes_its_test_tasks_wait() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::write(folder.path().join("build.gradle.kts"), "").expect("a build file");
        let waiting = waiting_for_debugger(
            task("gradle", &["test", "--tests", "A"]),
            5006,
            &jdk(),
            folder.path(),
        )
        .expect("a task");
        assert_eq!(waiting.args[0], "-I");
        assert!(waiting.args[1].ends_with("debug-5006.gradle"));
        assert_eq!(&waiting.args[2..], ["test", "--tests", "A"]);
        let script = std::fs::read_to_string(&waiting.args[1]).expect("the script");
        assert!(script.contains("port = 5006"));
    }

    #[test]
    fn the_program_runs_with_what_the_tool_found_and_what_the_entry_adds() {
        let jvm = Jvm {
            name: "App".to_owned(),
            target: Target::Program {
                file: PathBuf::from("/p/App.java"),
                config: Some(Box::new(LaunchConfig {
                    args: vec!["-v".to_owned()],
                    extra: serde_json::Map::from_iter([
                        ("classPaths".to_owned(), json!(["extra.jar"])),
                        ("javaHome".to_owned(), json!("/other")),
                    ]),
                    ..LaunchConfig::default()
                })),
            },
        };
        let ready = Ready {
            main_class: "app.App".to_owned(),
            class_path: vec!["/p/out".to_owned()],
            source_paths: vec!["/p/src".to_owned()],
            project_root: PathBuf::from("/p"),
            java_home: PathBuf::from("/jdk"),
        };
        let config = launch_config(&jvm, &ready, Path::new("/p"));
        assert_eq!(config.extra["mainClass"], "app.App");
        assert_eq!(config.extra["classPaths"], json!(["/p/out", "extra.jar"]));
        assert_eq!(config.extra["javaHome"], "/other");
        assert_eq!(config.cwd.as_deref(), Some("/p"));
        assert_eq!(config.args, ["-v"]);
        assert_eq!(config.adapters().expect("adapters"), [AdapterKind::Jvm]);
    }

    #[test]
    fn an_entry_of_the_launch_file_is_filled_in_unless_it_says_where_its_classes_are() {
        let folder = tempfile::tempdir().expect("folder");
        let source = folder.path().join("App.java");
        std::fs::write(
            &source,
            "class App { public static void main(String[] a) {} }",
        )
        .expect("a source");
        let entry = |json: serde_json::Value| {
            serde_json::from_value::<LaunchConfig>(json).expect("an entry")
        };
        let plain = entry(json!({"name": "App", "adapter": "java", "program": "App.java"}));
        let found = from_config(&plain, folder.path()).expect("filled in");
        assert!(matches!(found.target, Target::Program { ref file, .. } if *file == source));
        let by_class = entry(json!({"name": "App", "type": "java", "mainClass": "App"}));
        assert!(from_config(&by_class, folder.path()).is_some());
        let complete = entry(
            json!({"name": "App", "type": "java", "mainClass": "App", "classPaths": ["out"]}),
        );
        assert!(from_config(&complete, folder.path()).is_none());
        let other = entry(json!({"name": "Py", "type": "python", "program": "a.py"}));
        assert!(from_config(&other, folder.path()).is_none());
        let attach = entry(json!({"name": "A", "type": "java", "request": "attach", "port": 5005}));
        assert!(from_config(&attach, folder.path()).is_none());
    }

    #[test]
    fn the_programs_of_a_project_are_offered_by_class() {
        let folder = tempfile::tempdir().expect("folder");
        std::fs::create_dir_all(folder.path().join("src")).expect("src");
        std::fs::write(folder.path().join("src/Tool.kt"), "fun main() {}").expect("a source");
        let names: Vec<String> = programs_of(folder.path())
            .iter()
            .map(Launch::name)
            .collect();
        assert_eq!(names, ["Debug ToolKt"]);
    }
}
