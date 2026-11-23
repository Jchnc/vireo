//! End-to-end tests against a real shell in a pseudo-terminal (`ConPTY` on
//! Windows). The shells are started without any window.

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
    let mut options = run_script(
        "for /L %i in (1,1,200) do @echo line%i",
        "i=1; while [ $i -le 200 ]; do echo line$i; i=$((i+1)); done",
    );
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
