//! Programs run through the in-process SSH server, which starts real `sh`
//! processes. They stand in for a host: what the program does is real, the
//! pseudo-terminal is not (see [`ServerOptions::run_shell`]).

use std::time::Duration;

use crate::exec::{ExecEvent, Wait};
use crate::process::{Process, Pty};
use crate::testing::{KeyLogin, LocalShell, ServerOptions};

const WAIT: Duration = Duration::from_secs(10);

fn host() -> Option<KeyLogin> {
    if !LocalShell::available() {
        eprintln!("skipped: needs sh");
        return None;
    }
    Some(KeyLogin::with(ServerOptions {
        run_shell: true,
        ..ServerOptions::default()
    }))
}

#[test]
fn a_program_reads_the_input_it_is_given_until_it_ends() {
    let Some(login) = host() else { return };
    let session = login.connect();

    let process = session.spawn(Some("sh -c 'cat; echo done >&2'"), None);
    let collected = process.run(b"line one\nline two\n").expect("it ends");

    assert_eq!(collected.stdout_text(), "line one\nline two\n");
    assert_eq!(collected.stderr_text(), "done");
    assert_eq!(collected.status, Some(0));
}

#[test]
fn a_program_is_talked_to_while_it_runs() {
    let Some(login) = host() else { return };
    let session = login.connect();
    let process = session.spawn(
        Some("sh -c 'while read line; do echo \"got $line\"; done'"),
        None,
    );

    let mut heard = String::new();
    for word in ["alpha", "beta"] {
        process.input.send(format!("{word}\n").as_bytes()).unwrap();
        while !heard.ends_with(&format!("got {word}\n")) {
            match process.events.next(WAIT) {
                Ok(ExecEvent::Stdout(bytes)) => heard.push_str(&String::from_utf8_lossy(&bytes)),
                other => panic!("expected output, got {other:?}"),
            }
        }
    }
    assert_eq!(heard, "got alpha\ngot beta\n");

    // Closing the input ends the loop, and with it the program.
    process.input.close();
    assert_eq!(
        process.events.next(WAIT),
        Ok(ExecEvent::Exit(Some(0))),
        "the program ends with its input"
    );
    assert_eq!(process.events.next(WAIT), Err(Wait::Finished));
}

#[test]
fn letting_go_of_the_input_ends_it_too() {
    let Some(login) = host() else { return };
    let session = login.connect();
    let Process { events, input } = session.spawn(Some("sh -c 'cat >/dev/null; echo end'"), None);
    drop(input);
    let collected = events.collect(WAIT).expect("it ends");
    assert_eq!(collected.stdout_text(), "end\n");
}

#[test]
fn the_exit_code_of_a_program_is_reported() {
    let Some(login) = host() else { return };
    let session = login.connect();
    let collected = session
        .spawn(Some("sh -c 'echo oops >&2; exit 3'"), None)
        .run(b"")
        .expect("it ends");
    assert_eq!(collected.status, Some(3));
    assert_eq!(collected.stderr_text(), "oops");
}

#[test]
fn a_shell_runs_what_it_is_typed_on_a_pty_of_the_asked_size() {
    let Some(login) = host() else { return };
    let session = login.connect();
    let process = session.spawn(None, Some(Pty::xterm(100, 30)));

    process
        .input
        .send(b"echo from the shell\nexit 4\n")
        .unwrap();
    process.input.resize(120, 40);
    let collected = process.events.collect(WAIT).expect("the shell ends");

    assert_eq!(collected.stdout_text(), "from the shell\n");
    assert_eq!(collected.status, Some(4));
    // The window size is told at the start and again whenever it changes;
    // resizing right before the shell ends may not arrive.
    let sizes = login.server.state.window_sizes.lock().unwrap().clone();
    assert_eq!(sizes.first(), Some(&(100, 30)), "{sizes:?}");
}

#[test]
fn abandoning_a_program_that_never_stops_leaves_the_session_usable() {
    let Some(login) = host() else { return };
    let session = login.connect();
    let marker = login.server.on_disk("/home/tester/started");
    let process = session.spawn(
        Some("sh -c 'cd /home/tester; echo > started; sleep 60'"),
        None,
    );
    let deadline = std::time::Instant::now() + WAIT;
    while !marker.exists() {
        assert!(std::time::Instant::now() < deadline, "it never started");
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(process);
    // The channel is closed from our side; nothing is left to wait for, and
    // the session still works.
    let again = session
        .spawn(Some("sh -c 'echo alive'"), None)
        .run(b"")
        .expect("it ends");
    assert_eq!(again.stdout_text(), "alive\n");
}

#[test]
fn a_script_runs_in_its_folder_with_the_environment_it_is_given() {
    let Some(login) = host() else { return };
    std::fs::create_dir_all(login.server.on_disk("/home/tester/proj")).unwrap();
    let session = login.connect();

    let collected = session
        .spawn_in(
            "/home/tester/proj",
            &[
                ("GREETING".to_owned(), "hello 'big' world".to_owned()),
                // Not a name the shell accepts: left out, not run.
                ("A B; echo pwned".to_owned(), "x".to_owned()),
            ],
            Some("echo \"$GREETING\"; pwd; exit 5"),
            None,
        )
        .run(b"")
        .expect("it ends");

    let text = collected.stdout_text();
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("hello 'big' world"));
    assert!(
        lines
            .next()
            .is_some_and(|dir| dir.ends_with("/home/tester/proj")),
        "{text}"
    );
    assert!(!text.contains("pwned"), "{text}");
    assert_eq!(collected.status, Some(5));
}
