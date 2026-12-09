//! Debugging what build tools make: Kotlin compiled by `kotlinc`, a Maven project and a Gradle
//! project of Kotlin, each with the libraries the tool says it has. These are not part of the
//! normal test run: they need the tools, which are named by environment variables, and a JDK.
//! Run them with `cargo test -p vireo-jvm --test projects -- --ignored --test-threads 1`:
//!
//! - `VIREO_TEST_KOTLIN`: the folder a Kotlin compiler is unpacked to (it has `bin` and `lib`).
//! - `VIREO_TEST_MAVEN`: the folder of a Maven (it has `bin/mvn`).
//! - `VIREO_TEST_GRADLE`: the folder of a Gradle (it has `bin/gradle`).
//! - `VIREO_TEST_COROUTINES`: the jar of `kotlinx-coroutines-core-jvm`, for stepping through coroutines.

mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use support::{Session, jdk, locals, value_of};
use vireo_jvm::build::{self, Kotlin, Module, Tool};
use vireo_jvm::classpath;
use vireo_jvm::jdk::Jdk;
use vireo_jvm::launcher;
use vireo_jvm::plan::{self, Finders, Request};

const GREETER: &str = include_str!("fixtures/kotlin/Greeter.kt");

fn tool(variable: &str, program: &str) -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os(variable)?);
    let names = if cfg!(windows) {
        vec![format!("{program}.cmd"), format!("{program}.bat")]
    } else {
        vec![program.to_owned()]
    };
    names
        .into_iter()
        .map(|name| home.join("bin").join(name))
        .find(|path| path.is_file())
}

/// Runs a build command to its end.
fn run(program: &Path, args: &[String], dir: &Path, jdk: &Jdk) {
    let output = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env("JAVA_HOME", &jdk.home)
        .output()
        .expect("the build tool runs");
    assert!(
        output.status.success(),
        "{} failed:\n{}\n{}",
        program.display(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Copies a folder of fixtures.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("a folder").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a copy");
        }
    }
}

/// `path` as the system spells it in full, which is how a folder that was opened is.
fn long_name(path: &Path) -> PathBuf {
    let full = std::fs::canonicalize(path).expect("a folder");
    let text = full.display().to_string();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn fixtures(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn line_of(text: &str, needle: &str) -> usize {
    text.lines()
        .position(|line| line.contains(needle))
        .expect("the line")
        + 1
}

/// Starts a session of `class`, with a breakpoint on each of `lines` of `source`, and
/// runs to the first.
fn debug(
    class: &str,
    class_path: &[String],
    source: &Path,
    lines: &[usize],
    root: &Path,
) -> (Session, u64) {
    let breakpoints: Vec<_> = lines.iter().map(|line| json!({"line": line})).collect();
    debug_at(class, class_path, source, &breakpoints, root)
}

/// As [`debug`], with the breakpoints written out, which may have conditions.
fn debug_at(
    class: &str,
    class_path: &[String],
    source: &Path,
    breakpoints: &[serde_json::Value],
    root: &Path,
) -> (Session, u64) {
    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    session.request(
        "launch",
        &json!({"mainClass": class, "classPaths": class_path, "cwd": root, "projectRoot": root}),
    );
    session.event("initialized");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": breakpoints}),
    );
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    (session, thread)
}

#[test]
#[ignore = "needs a JDK and the Kotlin compiler"]
fn kotlin_breakpoints_bind_in_the_kt_file_and_show_kotlin_values() {
    let (Some(jdk), Some(home)) = (jdk(), std::env::var_os("VIREO_TEST_KOTLIN")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_KOTLIN is not set");
        return;
    };
    let kotlin = Kotlin {
        compiler: PathBuf::from(&home).join("bin").join(if cfg!(windows) {
            "kotlinc.bat"
        } else {
            "kotlinc"
        }),
        home: PathBuf::from(&home),
    };
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("src").join("Greeter.kt");
    std::fs::create_dir_all(source.parent().expect("a parent")).expect("src");
    std::fs::write(&source, GREETER).expect("the source");
    let out = folder.path().join("out");
    let command = build::kotlinc(&kotlin, &folder.path().join("src"), &out, &[]);
    run(&command.program, &command.args, &command.cwd, &jdk);

    let mut class_path = vec![out.display().to_string()];
    class_path.extend(
        kotlin
            .libraries()
            .iter()
            .map(|jar| jar.display().to_string()),
    );
    let lines = [
        line_of(GREETER, "sum += item.price"),
        line_of(GREETER, "\"Hello, $who\""),
    ];
    let (mut session, thread) = debug(
        "demo.GreeterKt",
        &class_path,
        &source,
        &lines,
        folder.path(),
    );

    // The line that makes the lambda stops in `main`, and the lambda's own body after it.
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "GreeterKt.main");
    assert_eq!(trace["stackFrames"][0]["line"], lines[1]);
    assert!(
        trace["stackFrames"][0]["source"]["path"]
            .as_str()
            .expect("a path")
            .ends_with("Greeter.kt")
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("stopped");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "who"), "\"Kotlin\"");
    session.request("continue", &json!({"threadId": thread}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");

    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "GreeterKt.total");
    assert_eq!(trace["stackFrames"][0]["line"], lines[0]);
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "sum"), "0");
    // A data class tells what it holds.
    assert!(
        value_of(&variables, "item").contains("Item(name=apple, price=3)"),
        "{variables:?}"
    );
    let frame = trace["stackFrames"][0]["id"].clone();
    let result = session.request(
        "evaluate",
        &json!({"expression": "item.price * 2 + sum", "frameId": frame, "context": "watch"}),
    );
    assert_eq!(result["result"], "6");
    // Kotlin makes an object by calling its class, and a data class is a class like another.
    for (expression, expected) in [
        ("Item(\"pear\", 5).price * 2", "10"),
        ("item instanceof Item", "true"),
        ("item is Item && items.size() == 2", "true"),
    ] {
        let result = session.request(
            "evaluate",
            &json!({"expression": expression, "frameId": frame, "context": "watch"}),
        );
        assert_eq!(result["result"], expected, "{expression}");
    }
    session.request("continue", &json!({"threadId": thread}));
    session.event("stopped");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "sum"), "3");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(session.output.contains("total = 8"), "{}", session.output);
}

/// The Kotlin compiler that `VIREO_TEST_KOTLIN` names.
fn kotlin() -> Option<Kotlin> {
    let home = PathBuf::from(std::env::var_os("VIREO_TEST_KOTLIN")?);
    let compiler = home.join("bin").join(if cfg!(windows) {
        "kotlinc.bat"
    } else {
        "kotlinc"
    });
    Some(Kotlin { compiler, home })
}

/// Plans, builds and finishes the program of `file`, the way the window does for a folder that
/// has no build file.
fn prepared(
    file: &Path,
    root: &Path,
    jdk: &Jdk,
    tool: &dyn Fn(Tool) -> Option<PathBuf>,
) -> (plan::Plan, plan::Ready) {
    let cache = root.join("cache");
    let plan = plan::prepare_with(
        &Request {
            file,
            root,
            class: None,
            java_home: None,
            cache: &cache,
        },
        &Finders {
            jdk: &|_| Some(jdk.clone()),
            tool: &|which, _| tool(which),
            kotlin: &kotlin,
        },
    )
    .expect("a plan");
    for build in &plan.builds {
        run(&build.program, &build.args, &build.cwd, jdk);
    }
    let ready = plan.finish().expect("ready");
    (plan, ready)
}

#[test]
#[ignore = "needs a JDK and the Kotlin compiler"]
fn a_kotlin_folder_without_a_build_file_is_compiled_and_debugged_across_its_packages() {
    let (Some(jdk), Some(_)) = (jdk(), kotlin()) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_KOTLIN is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("kotlin-folder"), folder.path());
    let main = folder.path().join("src/app/Main.kt");
    let (plan, ready) = prepared(&main, folder.path(), &jdk, &|_| None);
    assert_eq!(ready.main_class, "app.MainKt");

    let calc = folder.path().join("src/util/Calc.kt");
    let text = std::fs::read_to_string(&calc).expect("the source");
    let line = line_of(&text, "val scaled");
    let (mut session, thread) = debug(
        &ready.main_class,
        &ready.class_path,
        &calc,
        &[line],
        folder.path(),
    );
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "Calc.scale");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "value"), "1");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": calc}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("scaled = [3, 6, 9]"),
        "{}",
        session.output
    );

    // The same plan runs the program without a debugger, as the launcher of a terminal does.
    let output = launcher::java_command(&plan, &ready, &["again".into()])
        .output()
        .expect("java runs");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("scaled = [3, 6, 9]"));
}

#[test]
#[ignore = "needs a JDK and the Kotlin compiler"]
fn a_folder_of_kotlin_and_java_is_compiled_in_two_passes_and_debugged_across_both() {
    let (Some(jdk), Some(_)) = (jdk(), kotlin()) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_KOTLIN is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("mixed"), folder.path());
    let main = folder.path().join("src/app/Main.kt");
    let (plan, ready) = prepared(&main, folder.path(), &jdk, &|_| None);
    // Kotlin first, which reads the Java it needs, and then the Java that needs the Kotlin.
    assert_eq!(plan.builds.len(), 2);
    assert_eq!(ready.main_class, "app.MainKt");

    let shape = folder.path().join("src/app/Shape.kt");
    let helper = folder.path().join("src/app/Helper.java");
    let shape_text = std::fs::read_to_string(&shape).expect("the source");
    let helper_text = std::fs::read_to_string(&helper).expect("the source");
    let (mut session, thread) = debug(
        &ready.main_class,
        &ready.class_path,
        &shape,
        &[line_of(&shape_text, "val squared")],
        folder.path(),
    );
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": helper},
                "breakpoints": [{"line": line_of(&helper_text, "String text")}]}),
    );
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "Shape.area");
    assert_eq!(trace["stackFrames"][1]["name"], "Helper.describe");
    session.request("continue", &json!({"threadId": thread}));
    let stopped = session.event("stopped");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "Helper.describe");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "area"), "16");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": helper}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("shape: square of 16"),
        "{}",
        session.output
    );
}

#[test]
#[ignore = "needs a JDK and Maven"]
fn a_maven_project_is_built_and_debugged_with_its_libraries() {
    let (Some(jdk), Some(mvn)) = (jdk(), tool("VIREO_TEST_MAVEN", "mvn")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_MAVEN is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("maven"), folder.path());
    let module = Module::alone(folder.path().to_path_buf(), Tool::Maven);
    run(
        &mvn,
        &["-q".into(), "-B".into(), "compile".into()],
        folder.path(),
        &jdk,
    );
    let cache = folder.path().join("cache");
    let libraries = classpath::libraries(&module, &mvn, &jdk, &cache).expect("the libraries");
    assert!(
        libraries
            .class_path
            .iter()
            .any(|path| path.contains("guava")),
        "{libraries:?}"
    );
    assert!(
        libraries
            .source_paths
            .iter()
            .any(|path| path.ends_with("java")),
        "{libraries:?}"
    );
    // The answer is kept: the tool is not run again.
    let again =
        classpath::libraries(&module, Path::new("missing-tool"), &jdk, &cache).expect("cached");
    assert_eq!(again, libraries);

    let source = folder.path().join("src/main/java/demo/App.java");
    let text = std::fs::read_to_string(&source).expect("the source");
    let line = line_of(&text, "total += value");
    let (mut session, thread) = debug(
        "demo.App",
        &libraries.class_path,
        &source,
        &[line],
        folder.path(),
    );
    let variables = locals(&mut session, thread);
    let values = value_of(&variables, "values");
    assert!(
        values.contains("RegularImmutableList") || values.contains("ImmutableList"),
        "{values}"
    );
    assert_eq!(value_of(&variables, "total"), "0");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(session.output.contains("sum = 12"), "{}", session.output);
}

#[test]
#[ignore = "needs a JDK and Maven"]
fn a_maven_module_that_needs_a_sibling_is_built_from_its_parent_and_debugged_in_both() {
    let (Some(jdk), Some(mvn)) = (jdk(), tool("VIREO_TEST_MAVEN", "mvn")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_MAVEN is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    // The folder is left as the system gives it, which may be the 8.3 spelling of a Windows
    // account's temporary folder: the module is selected by its artifact, not by its path.
    let root = folder.path().to_path_buf();
    copy(&fixtures("maven-multi"), &root);
    let main = root.join("app/src/main/java/demo/Main.java");
    let (plan, ready) = prepared(&main, &root, &jdk, &|_| Some(mvn.clone()));
    assert_eq!(ready.main_class, "demo.Main");
    // The sibling's classes and sources are known too, so its code can be stepped into.
    assert!(
        ready
            .class_path
            .iter()
            .any(|path| path.replace('\\', "/").ends_with("core/target/classes")),
        "{:?}",
        ready.class_path
    );
    assert!(
        ready
            .source_paths
            .iter()
            .any(|path| path.replace('\\', "/").ends_with("core/src/main/java")),
        "{:?}",
        ready.source_paths
    );

    let greeter = root.join("core/src/main/java/lib/Greeter.java");
    let text = std::fs::read_to_string(&greeter).expect("the source");
    let line = line_of(&text, "String message");
    let (mut session, thread) = debug(
        &ready.main_class,
        &ready.class_path,
        &greeter,
        &[line],
        &root.join("app"),
    );
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "Greeter.greet");
    assert_eq!(trace["stackFrames"][1]["name"], "Main.main");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "who"), "\"modules\"");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": greeter}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("Hello, modules"),
        "{}",
        session.output
    );
    let output = launcher::java_command(&plan, &ready, &[])
        .output()
        .expect("java runs");
    assert!(String::from_utf8_lossy(&output.stdout).contains("Hello, modules"));
}

#[test]
#[ignore = "needs a JDK and Gradle"]
fn a_gradle_project_of_kotlin_is_built_and_debugged_with_its_libraries() {
    let (Some(jdk), Some(gradle)) = (jdk(), tool("VIREO_TEST_GRADLE", "gradle")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_GRADLE is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("gradle"), folder.path());
    let module = Module::alone(folder.path().to_path_buf(), Tool::Gradle);
    run(
        &gradle,
        &["-q".into(), "--console=plain".into(), "classes".into()],
        folder.path(),
        &jdk,
    );
    let cache = folder.path().join("cache");
    let libraries = classpath::libraries(&module, &gradle, &jdk, &cache).expect("the libraries");
    assert!(
        libraries
            .class_path
            .iter()
            .any(|path| path.contains("guava")),
        "{libraries:?}"
    );
    assert!(
        libraries
            .class_path
            .iter()
            .any(|path| path.contains("kotlin-stdlib")),
        "{libraries:?}"
    );

    let source = folder.path().join("src/main/kotlin/demo/Main.kt");
    let text = std::fs::read_to_string(&source).expect("the source");
    let line = line_of(&text, "out.add(value * 2)");
    let (mut session, thread) = debug(
        "demo.MainKt",
        &libraries.class_path,
        &source,
        &[line],
        folder.path(),
    );
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "MainKt.double");
    assert_eq!(trace["stackFrames"][1]["name"], "MainKt.main");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "value"), "1");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("doubled = [2, 4, 6]"),
        "{}",
        session.output
    );
}

/// A free port.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("a port")
        .local_addr()
        .expect("an address")
        .port()
}

/// Runs the test of `source` at `line` that a build tool started, which waits for the debugger on
/// `port`, to its end, with the debugger attached.
fn debug_tests(
    tool: std::process::Child,
    port: u16,
    source: &Path,
    line: usize,
    root: &Path,
) -> (Session, u64, std::process::Child) {
    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    // The build comes first, so the debugger tries until the tests wait for it.
    session.request(
        "attach",
        &json!({"hostName": "127.0.0.1", "port": port, "projectRoot": root, "timeout": 300_000}),
    );
    session.event("initialized");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": [{"line": line}]}),
    );
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    (session, thread, tool)
}

#[test]
#[ignore = "needs a JDK and Maven"]
fn a_maven_test_is_debugged_through_the_option_of_its_test_plugin() {
    let (Some(jdk), Some(mvn)) = (jdk(), tool("VIREO_TEST_MAVEN", "mvn")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_MAVEN is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("maven"), folder.path());
    let port = free_port();
    let tool = Command::new(&mvn)
        .args([
            "-q".to_owned(),
            "-B".to_owned(),
            "test".to_owned(),
            "-Dtest=AppTest#sumsTheValues".to_owned(),
            format!("-Dmaven.surefire.debug=-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:{port}"),
        ])
        .current_dir(folder.path())
        .env("JAVA_HOME", &jdk.home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("maven runs");
    let source = folder.path().join("src/test/java/demo/AppTest.java");
    let text = std::fs::read_to_string(&source).expect("the source");
    let line = line_of(&text, "assertEquals(expected, actual)");
    let (mut session, thread, mut tool) = debug_tests(tool, port, &source, line, folder.path());
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "expected"), "12");
    assert_eq!(value_of(&variables, "actual"), "12");
    // `this` is in the table of the compiler and is listed by the adapter: once.
    assert_eq!(
        variables
            .iter()
            .filter(|variable| variable["name"] == "this")
            .count(),
        1,
        "{variables:?}"
    );
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(tool.wait().expect("maven ends").success());
}

#[test]
#[ignore = "needs a JDK and Gradle"]
fn a_gradle_test_is_debugged_through_a_script_that_makes_its_test_tasks_wait() {
    let (Some(jdk), Some(gradle)) = (jdk(), tool("VIREO_TEST_GRADLE", "gradle")) else {
        eprintln!("skipped: no JDK, or VIREO_TEST_GRADLE is not set");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    copy(&fixtures("gradle"), folder.path());
    let port = free_port();
    let script = folder.path().join("debug.gradle");
    std::fs::write(&script, classpath::gradle_debug_script(port)).expect("the script");
    let tool = Command::new(&gradle)
        .args([
            "-q".to_owned(),
            "--console=plain".to_owned(),
            "-I".to_owned(),
            script.display().to_string(),
            "test".to_owned(),
            "--tests".to_owned(),
            "demo.MainTest.doublesTheValues".to_owned(),
        ])
        .current_dir(folder.path())
        .env("JAVA_HOME", &jdk.home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("gradle runs");
    let source = folder.path().join("src/test/kotlin/demo/MainTest.kt");
    let text = std::fs::read_to_string(&source).expect("the source");
    let line = line_of(&text, "assertEquals(listOf(2, 4, 6), result)");
    let (mut session, thread, mut tool) = debug_tests(tool, port, &source, line, folder.path());
    let variables = locals(&mut session, thread);
    assert!(
        value_of(&variables, "result").contains("size = 3"),
        "{variables:?}"
    );
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(tool.wait().expect("gradle ends").success());
}

/// What a session that is stopped is looking at: the top frame's name and line.
fn top_of(session: &mut Session, thread: u64) -> (String, i64) {
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    let frame = &trace["stackFrames"][0];
    (
        frame["name"].as_str().expect("a name").to_owned(),
        frame["line"].as_i64().expect("a line"),
    )
}

/// Steps with `command` and says where the program stopped.
fn step_to(session: &mut Session, thread: u64, command: &str) -> (String, i64) {
    let (name, line, _) = step_on_thread(session, thread, command);
    (name, line)
}

/// As [`step_to`], and says which thread stopped, which is another one when the coroutine went
/// on elsewhere.
fn step_on_thread(session: &mut Session, thread: u64, command: &str) -> (String, i64, u64) {
    session.request(command, &json!({"threadId": thread}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "step", "{command}");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    let (name, line) = top_of(session, thread);
    (name, line, thread)
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_over_a_suspension_goes_on_where_the_coroutine_does() {
    let (Some(jdk), Some(_), Some(library)) =
        (jdk(), kotlin(), std::env::var_os("VIREO_TEST_COROUTINES"))
    else {
        eprintln!("skipped: no JDK, VIREO_TEST_KOTLIN or VIREO_TEST_COROUTINES");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let root = long_name(folder.path());
    copy(&fixtures("coroutines"), &root);
    // The libraries of a folder with no build file are the jars of its `lib` folder.
    std::fs::create_dir_all(root.join("lib")).expect("lib");
    std::fs::copy(&library, root.join("lib/coroutines.jar")).expect("the library");
    let main = root.join("src/demo/Main.kt");
    let (_plan, ready) = prepared(&main, &root, &jdk, &|_| None);
    let text = std::fs::read_to_string(&main).expect("the source");
    let line = |needle: &str| i64::try_from(line_of(&text, needle)).expect("a line");

    let (mut session, thread) = debug(
        &ready.main_class,
        &ready.class_path,
        &main,
        &[line_of(&text, "val first = fetch(1)")],
        &root,
    );
    assert_eq!(
        top_of(&mut session, thread),
        ("MainKt.work".to_owned(), line("val first = fetch(1)"))
    );

    // Stepping into a suspend function does not stop where the compiler dispatches.
    assert_eq!(
        step_to(&mut session, thread, "stepIn"),
        ("MainKt.fetch".to_owned(), line("delay(20)"))
    );
    // Over the call that suspends, and on to what runs when it is done.
    assert_eq!(
        step_to(&mut session, thread, "next"),
        ("MainKt.fetch".to_owned(), line("val doubled"))
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "n"), "1");
    assert_eq!(
        step_to(&mut session, thread, "next"),
        ("MainKt.fetch".to_owned(), line("return doubled"))
    );
    // Out of the function, which was suspended, to the line that called it, which takes the result.
    assert_eq!(
        step_to(&mut session, thread, "stepOut"),
        ("MainKt.work".to_owned(), line("val first = fetch(1)"))
    );

    // Over the calls of `work`, each of which suspends: each next line, and no other.
    assert_eq!(
        step_to(&mut session, thread, "next"),
        ("MainKt.work".to_owned(), line("val second = fetch(2)"))
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "first"), "2");
    assert_eq!(
        step_to(&mut session, thread, "next"),
        ("MainKt.work".to_owned(), line("return first + second"))
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "second"), "4");

    // Out of `work`, which is done, to the coroutine that called it, which goes on.
    assert_eq!(
        step_to(&mut session, thread, "next"),
        (
            "MainKt.main (lambda)".to_owned(),
            line("val total = work()")
        )
    );
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "MainKt.main (lambda)");
    assert_eq!(
        step_to(&mut session, thread, "next"),
        ("MainKt.main (lambda)".to_owned(), line("println(\"total"))
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "total"), "6");

    session.request(
        "setBreakpoints",
        &json!({"source": {"path": main}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(session.output.contains("extra = 10"), "{}", session.output);
}

/// What differs between the programs of two coroutines that run at once, each of which calls
/// a suspend function twice in `work`.
struct Pair {
    fixture: &'static str,
    /// The line of the first call, where the breakpoint is, and of the second.
    first: &'static str,
    second: &'static str,
    /// What the second call gave the first coroutine, and what the program printed.
    second_value: &'static str,
    total: &'static str,
}

/// Steps over the suspending calls of the first of two coroutines that run at once on the
/// threads of a dispatcher: each step must end in the code of that coroutine, with its
/// variables, whatever the other one does meanwhile and on whichever thread this one goes on.
fn follow_the_first_of_two(pair: &Pair) {
    let (Some(jdk), Some(_), Some(library)) =
        (jdk(), kotlin(), std::env::var_os("VIREO_TEST_COROUTINES"))
    else {
        eprintln!("skipped: no JDK, VIREO_TEST_KOTLIN or VIREO_TEST_COROUTINES");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let root = long_name(folder.path());
    copy(&fixtures(pair.fixture), &root);
    std::fs::create_dir_all(root.join("lib")).expect("lib");
    std::fs::copy(&library, root.join("lib/coroutines.jar")).expect("the library");
    let main = root.join("src/demo/Main.kt");
    let (_plan, ready) = prepared(&main, &root, &jdk, &|_| None);
    let text = std::fs::read_to_string(&main).expect("the source");
    let line = |needle: &str| i64::try_from(line_of(&text, needle)).expect("a line");

    // Both coroutines run `work`; the breakpoint is for the first.
    let (mut session, thread) = debug_at(
        &ready.main_class,
        &ready.class_path,
        &main,
        &[json!({"line": line_of(&text, pair.first), "condition": "id == 1"})],
        &root,
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "id"), "1");

    let (name, at, thread) = step_on_thread(&mut session, thread, "next");
    assert_eq!((name.as_str(), at), ("MainKt.work", line(pair.second)));
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "id"), "1");
    assert_eq!(value_of(&variables, "first"), "2");

    let (name, at, thread) = step_on_thread(&mut session, thread, "next");
    assert_eq!(
        (name.as_str(), at),
        ("MainKt.work", line("return first + second"))
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "id"), "1");
    assert_eq!(value_of(&variables, "second"), pair.second_value);

    session.request(
        "setBreakpoints",
        &json!({"source": {"path": main}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(session.output.contains(pair.total), "{}", session.output);
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_over_follows_its_own_coroutine_while_another_one_runs_on_another_thread() {
    // The second coroutine is back in the same code, on its own thread, before the first goes on.
    follow_the_first_of_two(&Pair {
        fixture: "coroutines-parallel",
        first: "val first = fetch(id, 1)",
        second: "val second = fetch(id, 2)",
        second_value: "4",
        total: "total = 12",
    });
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_over_does_not_lose_a_coroutine_that_goes_on_before_its_thread_has_left() {
    // The work is done in no time on another thread: the coroutine goes on there while the
    // thread that suspended it is still at the end of the function, held by the debugger.
    for _ in 0..8 {
        follow_the_first_of_two(&Pair {
            fixture: "coroutines-hop",
            first: "val first = hop(id)",
            second: "val second = hop(id + 10)",
            second_value: "22",
            total: "total = 52",
        });
    }
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_out_of_a_suspend_lambda_that_ends_in_the_library_stops_in_the_code_that_goes_on() {
    let (Some(jdk), Some(_), Some(library)) =
        (jdk(), kotlin(), std::env::var_os("VIREO_TEST_COROUTINES"))
    else {
        eprintln!("skipped: no JDK, VIREO_TEST_KOTLIN or VIREO_TEST_COROUTINES");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let root = long_name(folder.path());
    copy(&fixtures("coroutines-lambda"), &root);
    std::fs::create_dir_all(root.join("lib")).expect("lib");
    std::fs::copy(&library, root.join("lib/coroutines.jar")).expect("the library");
    let main = root.join("src/demo/Main.kt");
    let (_plan, ready) = prepared(&main, &root, &jdk, &|_| None);
    let text = std::fs::read_to_string(&main).expect("the source");
    let line = |needle: &str| i64::try_from(line_of(&text, needle)).expect("a line");

    // In the lambda of `withContext`, which has been suspended and is back on a thread of the
    // other dispatcher.
    let (mut session, thread) = debug(
        &ready.main_class,
        &ready.class_path,
        &main,
        &[line_of(&text, "raw.uppercase()")],
        &root,
    );
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "raw"), "\"item-1\"");

    // Out of the lambda, which ends in the library that goes on with `load`: the stop is in
    // `load`, which has the result, and not nowhere.
    let (name, at, thread) = step_on_thread(&mut session, thread, "stepOut");
    assert_eq!((name.as_str(), at), ("MainKt.load", line("return text")));
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "text"), "\"ITEM-1\"");

    session.request(
        "setBreakpoints",
        &json!({"source": {"path": main}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("loaded = ITEM-1"),
        "{}",
        session.output
    );
}

/// A Kotlin program of one file that uses coroutines, built the way the window builds a folder.
struct Coroutines {
    _folder: tempfile::TempDir,
    root: PathBuf,
    main: PathBuf,
    ready: plan::Ready,
    text: String,
}

impl Coroutines {
    /// Builds the fixture `name`; `None` when a tool is missing.
    fn build(name: &str) -> Option<Self> {
        let (Some(jdk), Some(_), Some(library)) =
            (jdk(), kotlin(), std::env::var_os("VIREO_TEST_COROUTINES"))
        else {
            eprintln!("skipped: no JDK, VIREO_TEST_KOTLIN or VIREO_TEST_COROUTINES");
            return None;
        };
        let folder = tempfile::tempdir().expect("a folder");
        let root = long_name(folder.path());
        copy(&fixtures(name), &root);
        std::fs::create_dir_all(root.join("lib")).expect("lib");
        std::fs::copy(&library, root.join("lib/coroutines.jar")).expect("the library");
        let main = root.join("src/demo/Main.kt");
        let (_plan, ready) = prepared(&main, &root, &jdk, &|_| None);
        let text = std::fs::read_to_string(&main).expect("the source");
        Some(Self {
            _folder: folder,
            root,
            main,
            ready,
            text,
        })
    }

    /// Starts debugging with a breakpoint on the line that has `needle`.
    fn debug_at(&self, needle: &str) -> (Session, u64) {
        debug(
            &self.ready.main_class,
            &self.ready.class_path,
            &self.main,
            &[line_of(&self.text, needle)],
            &self.root,
        )
    }

    fn line(&self, needle: &str) -> i64 {
        i64::try_from(line_of(&self.text, needle)).expect("a line")
    }

    /// Takes the breakpoints away and lets the program run to its end.
    fn finish(&self, session: &mut Session, thread: u64) {
        session.request(
            "setBreakpoints",
            &json!({"source": {"path": self.main}, "breakpoints": []}),
        );
        session.request("continue", &json!({"threadId": thread}));
        session.event("terminated");
    }
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_out_of_a_plain_launch_goes_back_to_the_coroutine_that_waits_for_it() {
    let Some(program) = Coroutines::build("coroutines-launch") else {
        return;
    };
    let (mut session, thread) = program.debug_at("println(\"child says");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "greeting"), "\"hello\"");

    // Out of the work that `launch` started, which no coroutine of the program goes on with: the
    // stop is in the coroutine that waited for it, which the library goes on with, and not past
    // the code that runs on the way, at the end of the program.
    let (name, at, thread) = step_on_thread(&mut session, thread, "stepOut");
    assert_eq!(
        (name.as_str(), at),
        (
            "MainKt.main (lambda)",
            program.line("println(\"child is done")
        )
    );

    program.finish(&mut session, thread);
    assert!(
        session.output.contains("child says hello"),
        "{}",
        session.output
    );
    assert!(
        session.output.contains("child is done"),
        "{}",
        session.output
    );
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_out_of_a_launch_on_another_dispatcher_stops_in_the_coroutine_that_waits_for_it() {
    let Some(program) = Coroutines::build("coroutines-launch-default") else {
        return;
    };
    let (mut session, thread) = program.debug_at("println(\"child says");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "greeting"), "\"hello\"");

    // The thread of the work has nothing of the program to run after it, and the coroutine that
    // waited for it goes on on another thread: the stop is there, not nowhere.
    let (name, at, waiting) = step_on_thread(&mut session, thread, "stepOut");
    assert_ne!(waiting, thread);
    assert_eq!(
        (name.as_str(), at),
        (
            "MainKt.main (lambda)",
            program.line("println(\"child is done")
        )
    );

    program.finish(&mut session, waiting);
    assert!(
        session.output.contains("child is done"),
        "{}",
        session.output
    );
}

#[test]
#[ignore = "needs a JDK, the Kotlin compiler and the coroutines library"]
fn a_step_out_of_work_that_nothing_waits_for_lets_the_program_run_on() {
    let Some(program) = Coroutines::build("coroutines-launch-alone") else {
        return;
    };
    let (mut session, thread) = program.debug_at("println(\"child says");

    // No code of the program goes on after the work: there is nowhere to stop, and the step does
    // not end in the library that scheduled it.
    session.request("stepOut", &json!({"threadId": thread}));
    session.event("terminated");
    assert!(
        session.output.contains("main is done"),
        "{}",
        session.output
    );
}
