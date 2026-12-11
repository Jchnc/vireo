//! Sessions with a real Java virtual machine, which are not part of the normal test run: they
//! need a JDK on the machine (`JAVA_HOME` or the `PATH`) and take a few seconds each. Run them
//! with `cargo test -p vireo-jvm --test java -- --ignored --test-threads 1`.

mod support;

use std::path::PathBuf;

use serde_json::{Value, json};
use support::{Session, compile, jdk, locals, value_of};

const DEMO: &str = include_str!("fixtures/Demo.java");

/// The line of `Demo.java` that holds `needle`, from one.
fn line_of(needle: &str) -> usize {
    DEMO.lines()
        .position(|line| line.contains(needle))
        .expect("the line")
        + 1
}

/// A session of `Demo`, stopped at the first breakpoint.
struct Stopped {
    session: Session,
    source: PathBuf,
    thread: u64,
    frame: Value,
    _folder: tempfile::TempDir,
}

/// Starts `Demo` with a breakpoint in `main` and in `square`, and runs to the first.
fn start() -> Option<Stopped> {
    let jdk = jdk()?;
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("Demo.java");
    std::fs::write(&source, DEMO).expect("the source");
    let classes = compile(&jdk, &source, &folder.path().join("out"));

    let mut session = Session::start();
    let capabilities = session.request("initialize", &json!({"adapterID": "java"}));
    assert_eq!(capabilities["supportsConfigurationDoneRequest"], true);
    session.request(
        "launch",
        &json!({
            "mainClass": "Demo",
            "classPaths": [classes],
            "cwd": folder.path(),
            "projectRoot": folder.path(),
        }),
    );
    session.event("initialized");
    let breakpoints = session.request(
        "setBreakpoints",
        &json!({
            "source": {"path": source},
            "breakpoints": [{"line": line_of("total += square(i)")}, {"line": line_of("int result")}],
        }),
    );
    // The class is not loaded yet: the breakpoints wait for it.
    assert_eq!(breakpoints["breakpoints"][0]["verified"], false);
    session.request("setExceptionBreakpoints", &json!({"filters": ["uncaught"]}));
    session.request("configurationDone", &json!({}));

    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    let frame = trace["stackFrames"][0].clone();
    assert_eq!(frame["name"], "Demo.main");
    assert_eq!(frame["line"], line_of("total += square(i)"));
    let path = frame["source"]["path"].as_str().expect("a path");
    assert!(path.ends_with("Demo.java"), "{path}");
    Some(Stopped {
        session,
        source,
        thread,
        frame: frame["id"].clone(),
        _folder: folder,
    })
}

impl Stopped {
    fn eval(&mut self, text: &str) -> String {
        self.session.request(
            "evaluate",
            &json!({"expression": text, "frameId": self.frame, "context": "repl"}),
        )["result"]
            .as_str()
            .expect("a result")
            .to_owned()
    }

    /// What is inside the variable `name` of the frame.
    fn inside(&mut self, variables: &[Value], name: &str) -> Vec<Value> {
        let variable = variables
            .iter()
            .find(|variable| variable["name"] == name)
            .expect("the variable");
        let answer = self.session.request(
            "variables",
            &json!({"variablesReference": variable["variablesReference"]}),
        );
        answer["variables"].as_array().cloned().expect("a list")
    }

    fn step(&mut self, command: &str) -> Value {
        self.session
            .request(command, &json!({"threadId": self.thread}));
        self.session.event("stopped")
    }

    fn frames(&mut self) -> Vec<String> {
        let trace = self
            .session
            .request("stackTrace", &json!({"threadId": self.thread}));
        trace["stackFrames"]
            .as_array()
            .expect("frames")
            .iter()
            .map(|frame| frame["name"].as_str().expect("a name").to_owned())
            .collect()
    }
}

#[test]
#[ignore = "needs a JDK"]
fn the_variables_of_a_stopped_program_are_listed_and_opened() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    let variables = locals(&mut run.session, run.thread);
    assert_eq!(value_of(&variables, "total"), "0");
    assert_eq!(value_of(&variables, "text"), "\"hello\"");
    let list = value_of(&variables, "list");
    assert!(
        list.starts_with("ArrayList@") && list.ends_with("size = 3"),
        "{list}"
    );
    assert_eq!(value_of(&variables, "numbers"), "int[3]");
    assert_eq!(value_of(&variables, "color"), "Color.GREEN");
    assert!(
        value_of(&variables, "ann").contains("\"Ann (30)\""),
        "{variables:?}"
    );

    assert_eq!(run.inside(&variables, "numbers")[1]["value"], "5");
    assert_eq!(run.inside(&variables, "list")[2]["value"], "3");
    assert_eq!(run.inside(&variables, "map")[1]["value"], "\"b\" → 2");
    let ann = run.inside(&variables, "ann");
    assert_eq!(value_of(&ann, "name"), "\"Ann\"");
    assert_eq!(value_of(&ann, "age"), "30");

    // The static fields of the class are a scope of their own.
    let scopes = run
        .session
        .request("scopes", &json!({"frameId": run.frame}));
    assert_eq!(scopes["scopes"][1]["name"], "Static");
    let statics = run.session.request(
        "variables",
        &json!({"variablesReference": scopes["scopes"][1]["variablesReference"]}),
    );
    assert_eq!(
        value_of(statics["variables"].as_array().expect("a list"), "counter"),
        "5"
    );
}

#[test]
#[ignore = "needs a JDK"]
fn expressions_are_worked_out_in_the_program() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    for (expression, result) in [
        ("total + 40", "40"),
        ("list.size() * 2", "6"),
        ("ann.name", "\"Ann\""),
        ("numbers[1] + numbers.length", "8"),
        ("text.length()", "5"),
        ("text.toUpperCase()", "\"HELLO\""),
        ("map.get(\"b\")", "2"),
        ("Math.max(2, 3)", "3"),
        ("Demo.counter", "5"),
        ("\"n=\" + total", "\"n=0\""),
        ("ann.name.equals(\"Ann\")", "true"),
        ("color == Demo.Color.GREEN", "true"),
        ("(double) total / 4", "0.0"),
    ] {
        assert_eq!(run.eval(expression), result, "{expression}");
    }
    let refused = run.session.try_request(
        "evaluate",
        &json!({"expression": "nothing + 1", "frameId": run.frame}),
    );
    assert!(refused.is_err());

    // A variable is changed, and the change is seen.
    let scopes = run
        .session
        .request("scopes", &json!({"frameId": run.frame}));
    let reference = scopes["scopes"][0]["variablesReference"].clone();
    let changed = run.session.request(
        "setVariable",
        &json!({"variablesReference": reference, "name": "total", "value": "100"}),
    );
    assert_eq!(changed["value"], "100");
    assert_eq!(run.eval("total"), "100");
}

#[test]
#[ignore = "needs a JDK"]
fn expressions_test_types_and_make_objects_and_arrays_in_the_program() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    for (expression, result) in [
        ("ann instanceof Person", "true"),
        ("ann instanceof Demo.Person", "true"),
        ("ann instanceof Object", "true"),
        ("ann instanceof String", "false"),
        ("list instanceof List", "true"),
        ("list instanceof java.util.Collection", "true"),
        ("map instanceof Map && !(list instanceof Map)", "true"),
        ("numbers instanceof int[]", "true"),
        ("numbers instanceof long[]", "false"),
        ("text is CharSequence", "true"),
        ("new Person(\"Zed\", 7).age", "7"),
        ("new Person(\"Zed\", 7).name", "\"Zed\""),
        (
            "new StringBuilder(\"ab\").append(\"cd\").toString()",
            "\"abcd\"",
        ),
        ("new ArrayList<Integer>(list).size()", "3"),
        ("String(\"abc\")", "\"abc\""),
        ("new int[4].length", "4"),
        ("new int[] {7, 8, 9}[1]", "8"),
        ("new String[2].length", "2"),
        ("new String[] {\"x\", \"y\"}[1]", "\"y\""),
    ] {
        assert_eq!(run.eval(expression), result, "{expression}");
    }
    // An object that was made can be given to the program, as an argument.
    assert_eq!(run.eval("list.add(new Integer(9))"), "true");
    assert_eq!(run.eval("list.size()"), "4");

    let failure = |run: &mut Stopped, expression: &str| {
        run.session
            .try_request(
                "evaluate",
                &json!({"expression": expression, "frameId": run.frame, "context": "repl"}),
            )
            .expect_err(expression)
    };
    assert!(failure(&mut run, "list.removeIf(x -> x > 1)").contains("Lambdas"));
    assert!(failure(&mut run, "list.forEach(System.out::println)").contains("method references"));
    assert!(failure(&mut run, "new Person(\"only a name\")").contains("no constructor"));
    assert!(failure(&mut run, "new Nobody()").contains("Nobody"));
    assert!(failure(&mut run, "new Person(null, 1).name.length()").contains("null"));
}

#[test]
#[ignore = "needs a JDK"]
fn the_program_steps_into_over_and_out_of_a_call() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    // The step lands on a line that has a breakpoint, which may be the reason as well.
    let stopped = run.step("stepIn");
    assert!(["step", "breakpoint"].contains(&stopped["reason"].as_str().expect("a reason")));
    assert_eq!(run.frames(), ["Demo.square", "Demo.main"]);
    let variables = locals(&mut run.session, run.thread);
    assert_eq!(value_of(&variables, "n"), "0");

    assert_eq!(run.step("next")["reason"], "step");
    let variables = locals(&mut run.session, run.thread);
    assert_eq!(value_of(&variables, "result"), "0");

    run.step("stepOut");
    assert_eq!(run.frames(), ["Demo.main"]);
    // Stepping over the printing does not go into the library.
    let line = line_of("total += square(i)");
    assert_eq!(run.step("next")["reason"], "step");
    let trace = run
        .session
        .request("stackTrace", &json!({"threadId": run.thread}));
    assert_eq!(trace["stackFrames"][0]["line"], line + 1);
}

#[test]
#[ignore = "needs a JDK"]
fn the_program_runs_to_its_exception_and_ends() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    run.session.request(
        "setBreakpoints",
        &json!({"source": {"path": run.source}, "breakpoints": []}),
    );
    run.session
        .request("continue", &json!({"threadId": run.thread}));
    let stopped = run.session.event("stopped");
    assert_eq!(stopped["reason"], "exception");
    assert!(
        stopped["text"]
            .as_str()
            .expect("text")
            .contains("IllegalStateException: boom")
    );
    let info = run
        .session
        .request("exceptionInfo", &json!({"threadId": run.thread}));
    assert_eq!(info["exceptionId"], "java.lang.IllegalStateException");
    assert_eq!(info["description"], "boom");
    assert!(
        info["details"]["stackTrace"]
            .as_str()
            .expect("trace")
            .contains("Demo.main(Demo.java:")
    );

    run.session
        .request("continue", &json!({"threadId": run.thread}));
    let exited = run.session.event("exited");
    assert_eq!(exited["exitCode"], 1);
    run.session.event("terminated");
    let printed = run.session.output.replace("\r\n", "\n");
    assert!(printed.contains("round 0\nround 1\nround 2\n"), "{printed}");
    assert!(printed.contains("lambda 5\ntotal 5"), "{printed}");
    assert!(printed.contains("IllegalStateException: boom"), "{printed}");
}

#[test]
#[ignore = "needs a JDK"]
fn a_program_that_waits_for_a_debugger_is_attached_to() {
    use std::io::{BufRead as _, BufReader};
    use std::process::{Command, Stdio};

    let Some(jdk) = jdk() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("Demo.java");
    std::fs::write(&source, DEMO).expect("the source");
    let classes = compile(&jdk, &source, &folder.path().join("out"));
    // What a build tool does for its tests: starts the program, which waits.
    let mut program = Command::new(jdk.java())
        .arg("-agentlib:jdwp=transport=dt_socket,server=y,suspend=y,address=127.0.0.1:0")
        .arg("-cp")
        .arg(&classes)
        .arg("Demo")
        .stdout(Stdio::piped())
        .spawn()
        .expect("java runs");
    let mut lines = BufReader::new(program.stdout.take().expect("stdout")).lines();
    let said = lines.next().expect("a line").expect("text");
    let port: u16 = said
        .rsplit(':')
        .next()
        .expect("a port")
        .trim()
        .parse()
        .expect("a number");

    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    session.request(
        "attach",
        &json!({"hostName": "127.0.0.1", "port": port, "projectRoot": folder.path()}),
    );
    session.event("initialized");
    let line = line_of("int result");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": [{"line": line}]}),
    );
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    let variables = locals(&mut session, thread);
    assert_eq!(value_of(&variables, "n"), "0");

    // Leaving an attached program lets it go on.
    session.request("disconnect", &json!({"terminateDebuggee": false}));
    let rest: Vec<String> = lines.map_while(Result::ok).collect();
    assert!(rest.iter().any(|line| line.contains("round 2")), "{rest:?}");
    let _ = program.wait();
}

#[test]
#[ignore = "needs a JDK"]
fn a_program_that_connects_to_the_debugger_is_debugged_where_the_debugger_listens() {
    use std::process::Command;

    let Some(jdk) = jdk() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("Demo.java");
    std::fs::write(&source, DEMO).expect("the source");
    let classes = compile(&jdk, &source, &folder.path().join("out"));
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("a port")
        .local_addr()
        .expect("an address")
        .port();
    // The program is started a moment after the debugger waits for it, as a build tool does.
    let java = jdk.java();
    let starter = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(1));
        Command::new(java)
            .arg(format!(
                "-agentlib:jdwp=transport=dt_socket,server=n,suspend=y,address=127.0.0.1:{port}"
            ))
            .arg("-cp")
            .arg(&classes)
            .arg("Demo")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("java runs")
    });
    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    session.request(
        "attach",
        &json!({"hostName": "127.0.0.1", "port": port, "listen": true, "projectRoot": folder.path()}),
    );
    session.event("initialized");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": [{"line": line_of("int result")}]}),
    );
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "breakpoint");
    session.request("disconnect", &json!({"terminateDebuggee": true}));
    let mut program = starter.join().expect("started");
    let _ = program.wait();
}

#[test]
#[ignore = "needs a JDK"]
fn the_program_stops_at_its_first_line_when_asked_to() {
    let Some(jdk) = jdk() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("Demo.java");
    std::fs::write(&source, DEMO).expect("the source");
    let classes = compile(&jdk, &source, &folder.path().join("out"));
    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    session.request(
        "launch",
        &json!({
            "mainClass": "Demo",
            "classPaths": [classes],
            "cwd": folder.path(),
            "stopOnEntry": true,
        }),
    );
    session.event("initialized");
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    assert_eq!(stopped["reason"], "entry");
    let thread = stopped["threadId"].as_u64().expect("a thread");
    let trace = session.request("stackTrace", &json!({"threadId": thread}));
    assert_eq!(trace["stackFrames"][0]["name"], "Demo.main");
    assert_eq!(trace["stackFrames"][0]["line"], line_of("int total = 0"));
    session.request("continue", &json!({"threadId": thread}));
    session.event("terminated");
}

#[test]
#[ignore = "needs a JDK"]
fn terminating_ends_the_program_and_says_so_before_the_session_is_left() {
    let Some(mut run) = start() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    run.session.request("terminate", &json!({}));
    run.session.event("terminated");
    run.session.request("disconnect", &json!({}));
}

#[test]
#[ignore = "needs a JDK"]
fn classes_built_while_the_program_is_stopped_replace_the_loaded_ones_as_it_goes_on() {
    let Some(jdk) = jdk() else {
        eprintln!("skipped: no JDK with a compiler");
        return;
    };
    let folder = tempfile::tempdir().expect("a folder");
    let source = folder.path().join("Demo.java");
    std::fs::write(&source, DEMO).expect("the source");
    let out = folder.path().join("out");
    compile(&jdk, &source, &out);
    let mut session = Session::start();
    session.request("initialize", &json!({"adapterID": "java"}));
    session.request(
        "launch",
        &json!({"mainClass": "Demo", "classPaths": [out], "cwd": folder.path()}),
    );
    session.event("initialized");
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": [{"line": line_of("total += square(i)")}]}),
    );
    session.request("configurationDone", &json!({}));
    let stopped = session.event("stopped");
    let thread = stopped["threadId"].as_u64().expect("a thread");

    // The method that squares is changed and built again, while the program waits.
    std::thread::sleep(std::time::Duration::from_millis(50));
    let changed = DEMO.replace("int result = n * n;", "int result = n * n + 100;");
    std::fs::write(&source, changed).expect("the new source");
    compile(&jdk, &source, &out);
    session.request(
        "setBreakpoints",
        &json!({"source": {"path": source}, "breakpoints": []}),
    );
    session.request("continue", &json!({"threadId": thread}));
    session.wait_for_output("total 305");
    session.request("continue", &json!({"threadId": thread}));
}
