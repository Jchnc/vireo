#![allow(clippy::assert_is_empty)]

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};

use super::*;
use crate::exec::{ExecEvent, ExecStream};

fn event(line: &str) -> Option<(String, ChangeKind)> {
    parse_event(line.as_bytes())
}

#[test]
fn inotify_lines_become_changes() {
    use ChangeKind::{Created, Modified, Removed};
    let at = |path: &str, kind| Some((path.to_owned(), kind));
    assert_eq!(event("CREATE|/srv/a.rs"), at("/srv/a.rs", Created));
    assert_eq!(event("CREATE,ISDIR|/srv/sub/"), at("/srv/sub", Created));
    assert_eq!(event("MODIFY|/srv/a.rs"), at("/srv/a.rs", Modified));
    assert_eq!(event("DELETE|/srv/a.rs"), at("/srv/a.rs", Removed));
    assert_eq!(event("MOVED_FROM|/srv/a.rs"), at("/srv/a.rs", Removed));
    assert_eq!(event("MOVED_TO|/srv/b.rs"), at("/srv/b.rs", Created));
    assert_eq!(event("DELETE,ISDIR|/srv/d"), at("/srv/d", Removed));
    // Bars and spaces belong to the path.
    assert_eq!(event("MODIFY|/srv/a|b c.rs"), at("/srv/a|b c.rs", Modified));
    // A save's temporary file is not a change.
    assert_eq!(event("CREATE|/srv/.a.rs.vireo-tmp-00ff"), None);
    // Not changes.
    assert_eq!(event("IGNORED|/srv/a.rs"), None);
    assert_eq!(event("OPEN|/srv/a.rs"), None);
    assert_eq!(event("no separator"), None);
    assert_eq!(event("MODIFY|"), None);
}

#[test]
fn the_inotify_command_is_quoted_and_recursive() {
    let command = inotify_command("/srv/my app");
    assert!(command.starts_with("sh -c 'cd '\\''/srv/my app'\\'' || exit 3; exec inotifywait"));
    assert!(command.contains("--recursive"));
    assert!(command.contains("--event modify,create,delete,move"));
    assert!(command.contains(".git|node_modules|target"));
    assert!(command.contains("%e|%w%f"));
}

#[test]
fn lines_are_reassembled_across_chunks() {
    let mut pending = Vec::new();
    let mut lines = Vec::new();
    for chunk in [&b"one\ntw"[..], b"o\n", b"thr", b"ee\n\n"] {
        split_lines(&mut pending, chunk, |line| lines.push(line.to_vec()));
    }
    assert_eq!(
        lines,
        [
            b"one".to_vec(),
            b"two".to_vec(),
            b"three".to_vec(),
            Vec::new()
        ]
    );
    assert!(pending.is_empty());
}

#[test]
fn polling_slows_down_while_quiet() {
    let pace = PollPace {
        fastest: Duration::from_secs(2),
        slowest: Duration::from_secs(5),
    };
    let mut wait = pace.fastest;
    let mut waits = Vec::new();
    for _ in 0..5 {
        wait = pace.slower(wait);
        waits.push(wait.as_millis());
    }
    assert_eq!(waits, [3000, 4500, 5000, 5000, 5000]);
}

fn targets(files: &[&Path], dirs: &[&Path]) -> Targets {
    Targets {
        files: files.iter().map(|path| path.to_path_buf()).collect(),
        dirs: dirs.iter().map(|path| path.to_path_buf()).collect(),
    }
}

fn summary(changes: Vec<PathChange>, root: &Path) -> Vec<(String, ChangeKind)> {
    changes
        .into_iter()
        .map(|change| {
            let name = change.path.strip_prefix(root).unwrap().to_string_lossy();
            (name.replace('\\', "/"), change.kind)
        })
        .collect()
}

#[test]
fn the_poller_reports_changes_to_files_and_listings() {
    use ChangeKind::{Created, Modified, Removed};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (open, other) = (root.join("open.txt"), root.join("other.txt"));
    std::fs::write(&open, "one").unwrap();
    std::fs::write(&other, "x").unwrap();
    std::fs::create_dir(root.join("sub")).unwrap();
    let fs = vireo_fs::local();
    let watched = targets(&[&open], &[root]);
    let mut poller = Poller::default();

    // The first look only sets the baseline.
    assert!(poller.poll(&*fs, &watched).is_empty());
    assert!(poller.poll(&*fs, &watched).is_empty());

    std::fs::write(&open, "longer now").unwrap();
    std::fs::write(root.join("new.txt"), "n").unwrap();
    std::fs::remove_file(&other).unwrap();
    // A file inside a folder nobody looks at is not noticed.
    std::fs::write(root.join("sub").join("deep.txt"), "d").unwrap();
    assert_eq!(
        summary(poller.poll(&*fs, &watched), root),
        [
            ("new.txt".to_owned(), Created),
            ("open.txt".to_owned(), Modified),
            ("other.txt".to_owned(), Removed),
        ]
    );
    assert!(poller.poll(&*fs, &watched).is_empty());

    std::fs::remove_file(&open).unwrap();
    assert_eq!(
        summary(poller.poll(&*fs, &watched), root),
        [("open.txt".to_owned(), Removed)]
    );
    std::fs::write(&open, "back").unwrap();
    assert_eq!(
        summary(poller.poll(&*fs, &watched), root),
        [("open.txt".to_owned(), Created)]
    );
}

#[test]
fn a_vanished_folder_is_reported_and_new_targets_start_quietly() {
    use ChangeKind::Removed;
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    std::fs::write(sub.join("a.txt"), "a").unwrap();
    let fs = vireo_fs::local();
    let mut poller = Poller::default();
    assert!(poller.poll(&*fs, &targets(&[], &[&sub])).is_empty());

    std::fs::remove_dir_all(&sub).unwrap();
    assert_eq!(
        summary(poller.poll(&*fs, &targets(&[], &[&sub])), dir.path()),
        [
            ("sub".to_owned(), Removed),
            ("sub/a.txt".to_owned(), Removed)
        ]
    );

    // A target that shows up after the baseline was taken starts quietly.
    let again = dir.path().join("again");
    assert!(poller.poll(&*fs, &targets(&[&again], &[])).is_empty());
}

/// A host that answers the check for `inotifywait` as told and keeps the
/// stream of the watcher open, so that events can be sent at any time.
struct Host {
    inotify: bool,
    /// Whether every `inotifywait` ends as soon as it is made, as when the host's watch limit is
    /// too low for the tree: its sender is dropped before the watcher can read from it.
    ends_at_once: bool,
    senders: Mutex<Vec<Sender<ExecEvent>>>,
    commands: Mutex<Vec<String>>,
}

impl Host {
    fn new(inotify: bool) -> Arc<Self> {
        Arc::new(Self {
            inotify,
            ends_at_once: false,
            senders: Mutex::new(Vec::new()),
            commands: Mutex::new(Vec::new()),
        })
    }

    /// A host that has `inotifywait`, which fails each time it is started.
    fn failing() -> Arc<Self> {
        Arc::new(Self {
            inotify: true,
            ends_at_once: true,
            senders: Mutex::new(Vec::new()),
            commands: Mutex::new(Vec::new()),
        })
    }

    fn send(&self, line: &str) {
        let senders = self.senders.lock().unwrap();
        senders[0]
            .send(ExecEvent::Stdout(format!("{line}\n").into_bytes()))
            .unwrap();
    }
}

impl CommandRunner for Host {
    fn stream(&self, command: &str) -> ExecStream {
        self.commands.lock().unwrap().push(command.to_owned());
        let (sender, receiver) = mpsc::channel();
        if command.contains("command -v inotifywait") {
            if self.inotify {
                sender.send(ExecEvent::Stdout(b"yes\n".to_vec())).unwrap();
            }
            sender.send(ExecEvent::Exit(Some(0))).unwrap();
        } else if !self.ends_at_once {
            self.senders.lock().unwrap().push(sender);
        }
        ExecStream::from_channel(receiver)
    }
}

type Seen = Arc<Mutex<Vec<PathChange>>>;

fn start(
    host: Arc<Host>,
    fs: Arc<dyn Fs>,
    targets: WatchTargets,
    pace: PollPace,
) -> (RemoteWatcher, Seen) {
    let seen: Seen = Arc::default();
    let sink = Arc::clone(&seen);
    let watcher = RemoteWatcher::start(
        WatchConfig {
            runner: host,
            fs,
            fs_root: paths::root_for("box"),
            root: "/srv/app".to_owned(),
            targets,
            pace,
        },
        move |changes| sink.lock().unwrap().extend(changes),
    )
    .unwrap();
    (watcher, seen)
}

fn wait_for(seen: &Seen, count: usize) -> Vec<PathChange> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let now = seen.lock().unwrap().clone();
        if now.len() >= count {
            return now;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("no {count} changes; got {:?}", seen.lock().unwrap());
}

fn wait_for_senders(host: &Host) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while host.senders.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "inotifywait was never started");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn inotify_events_arrive_as_one_batch_with_mapped_paths() {
    let host = Host::new(true);
    let (watcher, seen) = start(
        Arc::clone(&host),
        vireo_fs::local(),
        WatchTargets::default(),
        PollPace::default(),
    );
    wait_for_senders(&host);

    host.send("CREATE|/srv/app/new.rs");
    host.send("MODIFY|/srv/app/new.rs");
    host.send("MODIFY|/srv/app/src/lib.rs");
    host.send("DELETE|/srv/app/old.rs");
    host.send("CREATE|/srv/elsewhere/x.rs");
    host.send("CREATE|/srv/app-two/y.rs");
    // A path that climbs out of the folder is not a change of it.
    host.send("CREATE|/srv/app/../other/z.rs");

    let changes = wait_for(&seen, 3);
    let root = paths::root_for("box");
    let mut got: Vec<_> = changes
        .iter()
        .map(|change| (change.path.clone(), change.kind))
        .collect();
    got.sort_by(|a, b| a.0.cmp(&b.0));
    let mut expected = vec![
        (root.join("srv/app/new.rs"), ChangeKind::Created),
        (root.join("srv/app/src/lib.rs"), ChangeKind::Modified),
        (root.join("srv/app/old.rs"), ChangeKind::Removed),
    ];
    expected.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(got, expected);
    // Paths outside the watched folder were not reported.
    thread::sleep(Duration::from_millis(400));
    assert_eq!(seen.lock().unwrap().len(), 3);
    drop(watcher);
}

#[test]
fn without_inotifywait_the_watcher_polls_the_targets() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("open.txt");
    std::fs::write(&file, "1").unwrap();
    let targets = WatchTargets::default();
    assert!(targets.set(vec![file.clone()], vec![dir.path().to_path_buf()]));
    assert!(!targets.set(vec![file.clone()], vec![dir.path().to_path_buf()]));
    let host = Host::new(false);
    let pace = PollPace {
        fastest: Duration::from_millis(30),
        slowest: Duration::from_millis(60),
    };
    let (watcher, seen) = start(Arc::clone(&host), vireo_fs::local(), targets, pace);
    // Give it time to take the baseline.
    thread::sleep(Duration::from_millis(250));

    std::fs::write(&file, "changed content").unwrap();
    std::fs::write(dir.path().join("new.txt"), "n").unwrap();

    let changes = wait_for(&seen, 2);
    let names: Vec<_> = changes
        .iter()
        .map(|change| (change.path.file_name().unwrap().to_owned(), change.kind))
        .collect();
    assert!(names.contains(&("open.txt".into(), ChangeKind::Modified)));
    assert!(names.contains(&("new.txt".into(), ChangeKind::Created)));
    // `inotifywait` was only asked about, never started.
    assert_eq!(host.commands.lock().unwrap().len(), 1);
    drop(watcher);
}

#[test]
fn an_inotifywait_that_keeps_failing_is_replaced_by_polling() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("open.txt");
    std::fs::write(&file, "1").unwrap();
    let targets = WatchTargets::default();
    targets.set(vec![file.clone()], Vec::new());
    let host = Host::failing();
    let pace = PollPace {
        fastest: Duration::from_millis(30),
        slowest: Duration::from_millis(60),
    };
    let (watcher, seen) = start(Arc::clone(&host), vireo_fs::local(), targets, pace);
    // The probe plus three starts, each ending as soon as it is made, with a pause of a second
    // after each; the deadline is far beyond that so that a busy machine does not trip it.
    let deadline = Instant::now() + Duration::from_secs(120);
    while host.commands.lock().unwrap().len() <= 3 {
        assert!(Instant::now() < deadline, "never fell back");
        thread::sleep(Duration::from_millis(10));
    }
    // Polling starts after the last pause; edits before its first look are
    // part of its baseline, so keep editing until one is noticed.
    let mut text = String::new();
    while seen.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "polling never saw the edits");
        text.push('x');
        std::fs::write(&file, &text).unwrap();
        thread::sleep(Duration::from_millis(100));
    }
    let changes = wait_for(&seen, 1);
    assert_eq!(changes[0].kind, ChangeKind::Modified);
    assert_eq!(
        host.commands.lock().unwrap().len(),
        4,
        "no `inotifywait` is started once polling took over"
    );
    drop(watcher);
}

/// A host that only transfers files.
struct FilesOnly;

impl CommandRunner for FilesOnly {
    fn stream(&self, _: &str) -> ExecStream {
        panic!("a connection for files must not be asked to run a program");
    }

    fn allows_exec(&self) -> bool {
        false
    }
}

#[test]
fn a_connection_for_files_polls_without_starting_a_program() {
    use crate::testing::{KeyLogin, ServerOptions};

    let login = KeyLogin::with(ServerOptions::default());
    let session = login.connect();
    let fs = Arc::new(crate::RemoteFs::new(session.clone()));
    let (sender, receiver) = mpsc::channel();
    let _watcher = RemoteWatcher::start(
        WatchConfig {
            runner: Arc::new(FilesOnly),
            fs: fs.clone(),
            fs_root: fs.root().to_path_buf(),
            root: "/home/tester".to_owned(),
            targets: WatchTargets::default(),
            pace: PollPace {
                fastest: Duration::from_millis(20),
                slowest: Duration::from_millis(40),
            },
        },
        move |changes| {
            let _ = sender.send(changes);
        },
    )
    .expect("starts");
    // Polling has nothing to look at until it is told what to, and the
    // runner panics if it is asked for a program: that no panic follows is
    // the proof.
    assert!(receiver.recv_timeout(Duration::from_millis(200)).is_err());
}
