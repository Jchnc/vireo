//! End-to-end tests against a real shell in a pseudo-terminal (`ConPTY` on
//! Windows). The shells are started without any window.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use vireo_terminal::{
    Key, Modifiers, SelectionKind, Snapshot, Terminal, TerminalError, TerminalEvent,
    TerminalOptions, ViewportPoint,
};

const TIMEOUT: Duration = Duration::from_secs(20);

struct Session {
    terminal: Terminal,
    events: Receiver<TerminalEvent>,
}

fn shell(program: &str, args: &[&str]) -> TerminalOptions {
    TerminalOptions {
        shell: Some(PathBuf::from(program)),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        ..TerminalOptions::default()
    }
}

/// A command that runs `script` and exits, using the platform's own shell.
fn run_script(windows: &str, unix: &str) -> TerminalOptions {
    if cfg!(windows) {
        shell("cmd.exe", &["/c", windows])
    } else {
        shell("/bin/sh", &["-c", unix])
    }
}

fn interactive() -> TerminalOptions {
    if cfg!(windows) {
        shell("cmd.exe", &[])
    } else {
        shell("/bin/sh", &["-i"])
    }
}

fn start(options: &TerminalOptions) -> Session {
    let (tx, events) = mpsc::channel();
    let terminal = Terminal::spawn(options, move |event| {
        let _ = tx.send(event);
    })
    .unwrap_or_else(|error| panic!("spawn failed: {error}"));
    Session { terminal, events }
}

impl Session {
    /// Waits for the shell to end and returns its exit code.
    fn wait_for_exit(&self) -> Option<i32> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            match self.events.recv_timeout(remaining) {
                Ok(TerminalEvent::Exited(code)) => return code,
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => panic!(
                    "shell did not exit in {TIMEOUT:?}; screen:\n{}",
                    self.terminal.snapshot().text()
                ),
                Err(RecvTimeoutError::Disconnected) => panic!("event channel closed"),
            }
        }
    }

    /// Polls the screen until `done` accepts it.
    fn wait_for(&self, what: &str, done: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let snapshot = self.terminal.snapshot();
            if done(&snapshot) {
                return snapshot;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; screen:\n{}",
                snapshot.text()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

fn has_line(snapshot: &Snapshot, expected: &str) -> bool {
    snapshot.text().lines().any(|line| line.trim() == expected)
}

#[test]
fn short_command_output_reaches_the_screen_before_exit() {
    let session = start(&run_script("echo hello", "echo hello"));

    let code = session.wait_for_exit();

    assert_eq!(code, Some(0));
    assert_eq!(session.terminal.process_exited(), Some(0));
    let snapshot = session.terminal.snapshot();
    assert!(has_line(&snapshot, "hello"), "screen:\n{}", snapshot.text());
}

#[test]
fn exit_code_is_reported() {
    let session = start(&run_script("exit 3", "exit 3"));

    assert_eq!(session.wait_for_exit(), Some(3));
    assert_eq!(session.terminal.process_exited(), Some(3));
}

#[test]
fn environment_and_working_directory_are_applied() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut options = run_script(
        "echo %TERM%:%COLORTERM%:%VIREO_X% & cd",
        "echo $TERM:$COLORTERM:$VIREO_X; pwd",
    );
    options.working_dir = Some(dir.path().to_path_buf());
    options.env = vec![("VIREO_X".to_owned(), "42".to_owned())];
    let session = start(&options);

    session.wait_for_exit();

    let snapshot = session.terminal.snapshot();
    assert!(
        has_line(&snapshot, "xterm-256color:truecolor:42"),
        "screen:\n{}",
        snapshot.text()
    );
    let name = dir
        .path()
        .file_name()
        .and_then(|name| name.to_str())
        .expect("utf8 name");
    assert!(
        snapshot.text().contains(name),
        "screen:\n{}",
        snapshot.text()
    );
}

#[test]
fn missing_shell_is_a_spawn_error() {
    let options = shell("vireo-no-such-shell-for-tests", &[]);

    let result = Terminal::spawn(&options, |_| {});

    assert!(matches!(result, Err(TerminalError::Spawn(_))));
}

#[test]
fn many_lines_fill_the_scrollback_which_can_be_scrolled() {
    // The lines come from one process that copies a file, not from a loop of the shell, which
    // runs at the pace of the machine and, when it is busy, is not done in any time that a test
    // could wait.
    let dir = tempfile::tempdir().expect("tempdir");
    let mut text = String::new();
    for number in 1..=200 {
        writeln!(text, "line{number}").expect("a string takes text");
    }
    std::fs::write(dir.path().join("lines.txt"), text).expect("the lines");
    let mut options = run_script("type lines.txt", "cat lines.txt");
    options.working_dir = Some(dir.path().to_path_buf());
    options.rows = 24;
    let session = start(&options);
    session.wait_for_exit();

    let live = session.terminal.snapshot();
    assert!(has_line(&live, "line200"), "screen:\n{}", live.text());
    assert!(live.history_size >= 150, "history: {}", live.history_size);
    assert_eq!(live.display_offset, 0);

    session.terminal.scroll(100);
    let back = session.terminal.snapshot();
    assert_eq!(back.display_offset, 100);
    assert!(!has_line(&back, "line200"));
    assert_eq!(back.cursor, None);
    assert!(
        back.text()
            .lines()
            .any(|line| line.trim().starts_with("line"))
    );

    session.terminal.scroll_to_bottom();
    assert_eq!(session.terminal.snapshot().display_offset, 0);
}

#[test]
fn selection_copies_text_from_the_screen() {
    let session = start(&run_script("echo selectable", "echo selectable"));
    session.wait_for_exit();
    let snapshot = session.terminal.snapshot();
    let line = snapshot
        .text()
        .lines()
        .position(|line| line.trim() == "selectable")
        .expect("output line on screen");
    let line = i32::try_from(line).expect("small");

    session
        .terminal
        .start_selection(ViewportPoint::new(line, 0), SelectionKind::Word);
    session
        .terminal
        .update_selection(ViewportPoint::new(line, 3));

    assert_eq!(
        session.terminal.selected_text().as_deref(),
        Some("selectable")
    );
}

#[test]
fn typing_and_pasting_reach_an_interactive_shell() {
    let session = start(&interactive());
    session.wait_for("a prompt", |snapshot| !snapshot.text().trim().is_empty());

    let typed = session
        .terminal
        .encode_key(Key::Char('x'), Modifiers::default());
    assert_eq!(typed, Some(b"x".to_vec()));
    session.terminal.write(b"echo vireo_typed\r");
    session.wait_for("typed command output", |snapshot| {
        has_line(snapshot, "vireo_typed")
    });

    session.terminal.paste("echo vireo_pasted\n");
    session.wait_for("pasted command output", |snapshot| {
        has_line(snapshot, "vireo_pasted")
    });

    session.terminal.write(b"exit\r");
    assert_eq!(session.wait_for_exit(), Some(0));
}

#[test]
fn resize_updates_the_grid_while_the_shell_runs() {
    let session = start(&interactive());
    session.wait_for("a prompt", |snapshot| !snapshot.text().trim().is_empty());

    session.terminal.resize(100, 30, 9, 18);

    let snapshot = session.terminal.snapshot();
    assert_eq!((snapshot.columns, snapshot.rows), (100, 30));
    assert_eq!(snapshot.cells.len(), 30);
    session.terminal.write(b"echo vireo_after_resize\r");
    session.wait_for("output after resize", |snapshot| {
        has_line(snapshot, "vireo_after_resize")
    });
}

#[test]
fn kill_ends_the_shell_and_reports_it() {
    let mut session = start(&interactive());
    session.wait_for("a prompt", |snapshot| !snapshot.text().trim().is_empty());
    assert_eq!(session.terminal.process_exited(), None);

    session.terminal.kill();

    assert_eq!(session.wait_for_exit(), None);
    assert_eq!(session.terminal.process_exited(), Some(-1));
    // The screen stays readable after the shell is gone.
    assert_eq!(session.terminal.snapshot().columns, 80);
    session.terminal.kill();
}

#[test]
fn dropping_a_running_terminal_does_not_hang() {
    let session = start(&interactive());
    session.wait_for("a prompt", |snapshot| !snapshot.text().trim().is_empty());

    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(session);
        let _ = done_tx.send(());
    });

    done_rx.recv_timeout(TIMEOUT).expect("drop finished");
}

#[test]
fn dropping_a_finished_terminal_does_not_hang() {
    let session = start(&run_script("echo done", "echo done"));
    session.wait_for_exit();

    let (done_tx, done_rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(session);
        let _ = done_tx.send(());
    });

    done_rx.recv_timeout(TIMEOUT).expect("drop finished");
}

#[test]
fn a_command_line_runs_and_its_exit_code_is_reported() {
    let mut options = if cfg!(windows) {
        shell("cmd.exe", &[])
    } else {
        shell("/bin/sh", &[])
    };
    options.command = Some(
        if cfg!(windows) {
            "echo vireo_command & exit 5"
        } else {
            "echo vireo_command; exit 5"
        }
        .to_owned(),
    );
    let session = start(&options);

    assert_eq!(session.wait_for_exit(), Some(5));
    let snapshot = session.terminal.snapshot();
    assert!(
        has_line(&snapshot, "vireo_command"),
        "screen:\n{}",
        snapshot.text()
    );
}

#[test]
fn respawning_runs_again_in_the_same_terminal_and_can_keep_the_screen() {
    let options = run_script("echo first_run", "echo first_run");
    let mut session = start(&options);
    session.wait_for_exit();

    let again = run_script("echo second_run", "echo second_run");
    session.terminal.respawn(&again, false).expect("respawn");
    let mut reader = session.terminal.output_reader();

    assert_eq!(session.wait_for_exit(), Some(0));
    // The reader only sees what the new shell printed.
    let output = session.terminal.read_output(&mut reader, 1000, true);
    assert!(output.lines.iter().any(|line| line == "second_run"));
    assert!(!output.lines.iter().any(|line| line == "first_run"));
    // A new pseudo-console may clear the screen, which moves what was there
    // into the history: it is kept either way.
    let everything: Vec<String> = session
        .terminal
        .cell_lines()
        .iter()
        .map(|line| line.text().to_owned())
        .collect();
    assert!(everything.iter().any(|line| line == "first_run"));
    assert!(everything.iter().any(|line| line == "second_run"));
    assert_eq!(session.terminal.process_exited(), Some(0));
}

#[test]
fn respawning_with_clear_starts_from_an_empty_screen() {
    let options = run_script("echo first_run", "echo first_run");
    let mut session = start(&options);
    session.wait_for_exit();

    let again = run_script("echo second_run", "echo second_run");
    session.terminal.respawn(&again, true).expect("respawn");

    session.wait_for_exit();
    let snapshot = session.terminal.snapshot();
    assert!(
        !has_line(&snapshot, "first_run"),
        "screen:\n{}",
        snapshot.text()
    );
    assert!(
        has_line(&snapshot, "second_run"),
        "screen:\n{}",
        snapshot.text()
    );
}

#[test]
fn respawning_over_a_running_shell_replaces_it() {
    let mut session = start(&interactive());
    session.wait_for("a prompt", |snapshot| !snapshot.text().trim().is_empty());

    let again = run_script("echo replaced", "echo replaced");
    session.terminal.respawn(&again, true).expect("respawn");

    assert_eq!(session.wait_for_exit(), Some(0));
    assert!(has_line(&session.terminal.snapshot(), "replaced"));
}

#[test]
fn the_lines_a_command_printed_are_read_back_whole() {
    let long = "x".repeat(150);
    let mut options = run_script(
        &format!("echo first line& echo {long}& echo last line"),
        &format!("echo first line; echo {long}; echo last line"),
    );
    options.columns = 80;
    let session = start(&options);
    let mut reader = session.terminal.output_reader();

    session.wait_for_exit();
    let output = session.terminal.read_output(&mut reader, 1000, true);

    assert!(!output.restarted);
    let lines: Vec<&str> = output
        .lines
        .iter()
        .map(String::as_str)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(lines, ["first line", long.as_str(), "last line"]);
}

#[test]
fn a_command_line_runs_in_the_default_shell_and_its_exit_code_is_reported() {
    let options = TerminalOptions {
        command: Some("echo vireo_default; exit 3".to_owned()),
        ..TerminalOptions::default()
    };
    let session = start(&options);

    assert_eq!(session.wait_for_exit(), Some(3));
    let snapshot = session.terminal.snapshot();
    assert!(
        has_line(&snapshot, "vireo_default"),
        "screen:\n{}",
        snapshot.text()
    );
}
