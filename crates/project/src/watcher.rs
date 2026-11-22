use std::collections::BTreeMap;
use std::io;
use std::mem;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Quiet time after the last event before a batch is delivered.
const QUIET_PERIOD: Duration = Duration::from_millis(75);
/// Longest a batch is held back while events keep arriving.
const MAX_DELAY: Duration = Duration::from_millis(500);

/// What happened to a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// The path appeared, including the destination of a rename.
    Created,
    /// The path's contents or metadata changed.
    Modified,
    /// The path disappeared, including the source of a rename.
    Removed,
}

/// A net change to one absolute path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathChange {
    /// Absolute path, built from the watched root.
    pub path: PathBuf,
    /// What happened to it.
    pub kind: ChangeKind,
}

/// Failure to start watching a project.
#[derive(Debug, thiserror::Error)]
pub enum WatchError {
    /// The platform watcher could not be created or attached to the root.
    #[error("file watcher failed: {0}")]
    Notify(#[from] notify::Error),
    /// The coalescing thread could not be started.
    #[error("cannot start the watcher thread: {0}")]
    Thread(#[from] io::Error),
}

enum Message {
    Event(Event),
    Stop,
}

/// Watches a project directory recursively and reports batches of changes.
///
/// Dropping the watcher stops it and its background thread; a batch that is
/// still being collected is discarded.
pub struct ProjectWatcher {
    _watcher: RecommendedWatcher,
    stop: mpsc::Sender<Message>,
}

impl ProjectWatcher {
    /// Starts watching `root`.
    ///
    /// `on_changes` runs on a background thread. Events are held until the
    /// tree has been quiet for 75 ms, or for at most 500 ms under constant
    /// activity, then delivered as one deduplicated batch with a single net
    /// change per path. Nothing inside `.git` is reported.
    pub fn new(
        root: &Path,
        on_changes: impl Fn(Vec<PathChange>) + Send + 'static,
    ) -> Result<Self, WatchError> {
        let (tx, rx) = mpsc::channel::<Message>();
        let handler_tx = tx.clone();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<Event>| match result {
                Ok(event) => {
                    let _ = handler_tx.send(Message::Event(event));
                }
                Err(err) => tracing::warn!(%err, "project watcher error"),
            })?;
        watcher.watch(root, RecursiveMode::Recursive)?;

        let root = root.to_path_buf();
        thread::Builder::new()
            .name("project-watcher".into())
            .spawn(move || run(&root, &rx, &on_changes))?;

        Ok(Self {
            _watcher: watcher,
            stop: tx,
        })
    }
}

impl Drop for ProjectWatcher {
    fn drop(&mut self) {
        let _ = self.stop.send(Message::Stop);
    }
}

fn run(root: &Path, rx: &mpsc::Receiver<Message>, on_changes: &impl Fn(Vec<PathChange>)) {
    let mut pending = Coalescer::default();
    let mut batch_started: Option<Instant> = None;

    loop {
        let received = match batch_started {
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(started) => {
                let until_cap = (started + MAX_DELAY).saturating_duration_since(Instant::now());
                rx.recv_timeout(QUIET_PERIOD.min(until_cap))
            }
        };

        match received {
            Ok(Message::Event(event)) => {
                pending.absorb(root, &event);
                batch_started = if pending.is_empty() {
                    None
                } else {
                    batch_started.or_else(|| Some(Instant::now()))
                };
                // A steady stream of events never hits the quiet period, so
                // the cap is checked here as well.
                if batch_started.is_some_and(|started| started.elapsed() >= MAX_DELAY) {
                    flush(&mut pending, &mut batch_started, on_changes);
                }
            }
            Err(RecvTimeoutError::Timeout) => flush(&mut pending, &mut batch_started, on_changes),
            Ok(Message::Stop) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn flush(
    pending: &mut Coalescer,
    batch_started: &mut Option<Instant>,
    on_changes: &impl Fn(Vec<PathChange>),
) {
    *batch_started = None;
    let changes = pending.drain();
    if !changes.is_empty() {
        on_changes(changes);
    }
}

/// Folds raw events into one net change per path.
#[derive(Default)]
struct Coalescer {
    changes: BTreeMap<PathBuf, ChangeKind>,
}

impl Coalescer {
    fn absorb(&mut self, root: &Path, event: &Event) {
        for (path, kind) in classify(event) {
            if !is_inside_git(root, &path) {
                self.record(path, kind);
            }
        }
    }

    fn record(&mut self, path: PathBuf, kind: ChangeKind) {
        match merge(self.changes.get(&path).copied(), kind) {
            Some(merged) => {
                self.changes.insert(path, merged);
            }
            None => {
                self.changes.remove(&path);
            }
        }
    }

    fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    fn drain(&mut self) -> Vec<PathChange> {
        mem::take(&mut self.changes)
            .into_iter()
            // Writing a file also touches its directory; consumers only care
            // about the file.
            .filter(|(path, kind)| !(*kind == ChangeKind::Modified && path.is_dir()))
            .map(|(path, kind)| PathChange { path, kind })
            .collect()
    }
}

/// Combines the change already recorded for a path with a newer one.
///
/// `None` means the two cancel out: the path came and went within the batch.
fn merge(previous: Option<ChangeKind>, next: ChangeKind) -> Option<ChangeKind> {
    use ChangeKind::{Created, Modified, Removed};

    match (previous, next) {
        (None, next) => Some(next),
        (Some(Created), Removed) => None,
        (Some(Created), Created | Modified) => Some(Created),
        // Editors that save through a temporary file remove and recreate the
        // target; to a reader of the file that is an in-place change.
        (Some(Removed | Modified), Created | Modified) => Some(Modified),
        (Some(Removed | Modified), Removed) => Some(Removed),
    }
}

fn is_inside_git(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .any(|component| component.as_os_str() == ".git")
}

/// Turns one notify event into per-path changes.
fn classify(event: &Event) -> Vec<(PathBuf, ChangeKind)> {
    let all = |kind: ChangeKind| {
        event
            .paths
            .iter()
            .map(|path| (path.clone(), kind))
            .collect::<Vec<_>>()
    };
    // Some backends cannot say what happened; the file system can.
    let by_existence = |present: ChangeKind| {
        event
            .paths
            .iter()
            .map(|path| {
                let kind = if path.symlink_metadata().is_ok() {
                    present
                } else {
                    ChangeKind::Removed
                };
                (path.clone(), kind)
            })
            .collect::<Vec<_>>()
    };

    match event.kind {
        EventKind::Access(_) => Vec::new(),
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
            all(ChangeKind::Created)
        }
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            all(ChangeKind::Removed)
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => event
            .paths
            .iter()
            .enumerate()
            .map(|(position, path)| {
                let kind = if position == 0 {
                    ChangeKind::Removed
                } else {
                    ChangeKind::Created
                };
                (path.clone(), kind)
            })
            .collect(),
        EventKind::Modify(ModifyKind::Name(_)) => by_existence(ChangeKind::Created),
        EventKind::Modify(_) => all(ChangeKind::Modified),
        EventKind::Any | EventKind::Other => by_existence(ChangeKind::Modified),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;

    use notify::event::{CreateKind, DataChange, RemoveKind};
    use tempfile::TempDir;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn event(kind: EventKind, paths: &[&Path]) -> Event {
        let mut event = Event::new(kind);
        for path in paths {
            event = event.add_path((*path).to_path_buf());
        }
        event
    }

    fn drained(coalescer: &mut Coalescer) -> Vec<(PathBuf, ChangeKind)> {
        coalescer
            .drain()
            .into_iter()
            .map(|change| (change.path, change.kind))
            .collect()
    }

    fn wait_for(
        rx: &mpsc::Receiver<Vec<PathChange>>,
        mut done: impl FnMut(&[PathChange]) -> bool,
    ) -> Vec<PathChange> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let batch = rx
                .recv_timeout(left)
                .expect("expected change batch within the timeout");
            if done(&batch) {
                return batch;
            }
        }
    }

    fn has(batch: &[PathChange], path: &Path, kinds: &[ChangeKind]) -> bool {
        batch
            .iter()
            .any(|change| change.path == path && kinds.contains(&change.kind))
    }

    #[test]
    fn rename_with_both_paths_is_remove_plus_create() {
        let from = Path::new("/p/old.txt");
        let to = Path::new("/p/new.txt");

        let changes = classify(&event(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[from, to],
        ));

        assert_eq!(
            changes,
            [
                (from.to_path_buf(), ChangeKind::Removed),
                (to.to_path_buf(), ChangeKind::Created)
            ]
        );
    }

    #[test]
    fn half_renames_map_to_a_single_side() {
        let path = Path::new("/p/file.txt");

        let from = classify(&event(
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            &[path],
        ));
        let to = classify(&event(
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            &[path],
        ));

        assert_eq!(from, [(path.to_path_buf(), ChangeKind::Removed)]);
        assert_eq!(to, [(path.to_path_buf(), ChangeKind::Created)]);
    }

    #[test]
    fn ambiguous_rename_is_decided_by_stat() {
        let dir = TempDir::new().expect("temp dir");
        let present = dir.path().join("present.txt");
        let absent = dir.path().join("absent.txt");
        fs::write(&present, "x").expect("write");

        let changes = classify(&event(
            EventKind::Modify(ModifyKind::Name(RenameMode::Any)),
            &[&absent, &present],
        ));

        assert_eq!(
            changes,
            [
                (absent, ChangeKind::Removed),
                (present, ChangeKind::Created)
            ]
        );
    }

    #[test]
    fn access_events_are_ignored() {
        let path = Path::new("/p/file.txt");

        let changes = classify(&event(
            EventKind::Access(notify::event::AccessKind::Any),
            &[path],
        ));

        assert_eq!(changes.len(), 0);
    }

    #[test]
    fn merge_collapses_event_sequences() {
        use ChangeKind::{Created, Modified, Removed};

        assert_eq!(merge(None, Modified), Some(Modified));
        assert_eq!(merge(Some(Created), Modified), Some(Created));
        assert_eq!(merge(Some(Created), Removed), None);
        assert_eq!(merge(Some(Removed), Created), Some(Modified));
        assert_eq!(merge(Some(Modified), Removed), Some(Removed));
        assert_eq!(merge(Some(Modified), Modified), Some(Modified));
    }

    #[test]
    fn coalescer_drops_git_paths_and_transient_files() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        let kept = root.join("kept.txt");
        let transient = root.join("transient.txt");
        let mut coalescer = Coalescer::default();
        fs::write(&kept, "x").expect("write");

        coalescer.absorb(root, &event(EventKind::Create(CreateKind::File), &[&kept]));
        coalescer.absorb(
            root,
            &event(
                EventKind::Modify(ModifyKind::Data(DataChange::Content)),
                &[&kept],
            ),
        );
        coalescer.absorb(
            root,
            &event(EventKind::Create(CreateKind::File), &[&transient]),
        );
        coalescer.absorb(
            root,
            &event(EventKind::Remove(RemoveKind::File), &[&transient]),
        );
        coalescer.absorb(
            root,
            &event(
                EventKind::Create(CreateKind::File),
                &[&root.join(".git").join("index.lock")],
            ),
        );

        assert_eq!(drained(&mut coalescer), [(kept, ChangeKind::Created)]);
    }

    #[test]
    fn modified_directories_are_not_reported() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        let mut coalescer = Coalescer::default();

        coalescer.absorb(
            root,
            &event(
                EventKind::Modify(ModifyKind::Data(DataChange::Any)),
                &[root],
            ),
        );

        assert_eq!(drained(&mut coalescer).len(), 0);
    }

    #[test]
    fn reports_create_modify_and_remove_of_a_file() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::create_dir(root.join("sub")).expect("create dir");
        let (tx, rx) = mpsc::channel();
        let _watcher = ProjectWatcher::new(root, move |batch| {
            let _ = tx.send(batch);
        })
        .expect("watcher starts");
        let file = root.join("sub").join("note.txt");

        fs::write(&file, "one").expect("write");
        wait_for(&rx, |batch| {
            has(batch, &file, &[ChangeKind::Created, ChangeKind::Modified])
        });

        fs::write(&file, "two, longer").expect("rewrite");
        wait_for(&rx, |batch| has(batch, &file, &[ChangeKind::Modified]));

        fs::remove_file(&file).expect("remove");
        wait_for(&rx, |batch| has(batch, &file, &[ChangeKind::Removed]));
    }

    #[test]
    fn git_directory_activity_is_not_reported() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::create_dir(root.join(".git")).expect("create dir");
        let (tx, rx) = mpsc::channel();
        let _watcher = ProjectWatcher::new(root, move |batch| {
            let _ = tx.send(batch);
        })
        .expect("watcher starts");
        let visible = root.join("visible.txt");

        fs::write(root.join(".git").join("index.lock"), "x").expect("write");
        fs::write(&visible, "x").expect("write");

        let mut seen = Vec::new();
        wait_for(&rx, |batch| {
            seen.extend(batch.iter().map(|change| change.path.clone()));
            has(
                batch,
                &visible,
                &[ChangeKind::Created, ChangeKind::Modified],
            )
        });
        assert!(seen.iter().all(|path| !is_inside_git(root, path)));
    }

    #[test]
    fn dropping_the_watcher_ends_its_thread() {
        let dir = TempDir::new().expect("temp dir");
        let marker = Arc::new(());
        let held = Arc::clone(&marker);
        let watcher = ProjectWatcher::new(dir.path(), move |_| {
            drop(Arc::clone(&held));
        })
        .expect("watcher starts");
        assert_eq!(Arc::strong_count(&marker), 2);

        drop(watcher);

        let deadline = Instant::now() + TIMEOUT;
        while Arc::strong_count(&marker) > 1 {
            assert!(Instant::now() < deadline, "watcher thread did not stop");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn missing_root_is_an_error() {
        let dir = TempDir::new().expect("temp dir");

        let result = ProjectWatcher::new(&dir.path().join("absent"), |_| {});

        assert!(matches!(result, Err(WatchError::Notify(_))));
    }
}
