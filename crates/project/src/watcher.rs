use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use vireo_fs::{ChangeBatch, ChangeKind, PathChange};

use crate::walk;

/// Quiet time after the last event before a batch is delivered.
const QUIET_PERIOD: Duration = Duration::from_millis(75);
/// Longest a batch is held back while events keep arriving.
const MAX_DELAY: Duration = Duration::from_millis(500);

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

/// How the folders of a project are watched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strategy {
    /// One recursive watch of the root, which Windows and macOS provide themselves.
    Native,
    /// A watch for each folder that is not ignored, added as folders appear. Linux has no
    /// recursive watch, so notify makes one for every folder below the root, `node_modules` and
    /// `target` among them, which in a large project uses up the watches a user is allowed.
    PerFolder,
}

impl Strategy {
    const fn of_platform() -> Self {
        if cfg!(target_os = "linux") {
            Self::PerFolder
        } else {
            Self::Native
        }
    }
}

type SharedWatcher = Arc<Mutex<RecommendedWatcher>>;

fn locked(watcher: &Mutex<RecommendedWatcher>) -> MutexGuard<'_, RecommendedWatcher> {
    // A watcher that a panic left locked is still one that can be asked to watch.
    watcher
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Watches a project directory recursively and reports batches of changes.
///
/// Dropping the watcher stops it and its background thread; a batch that is
/// still being collected is discarded.
pub struct ProjectWatcher {
    _watcher: SharedWatcher,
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
        Self::start(
            root,
            RecursiveMode::Recursive,
            Strategy::of_platform(),
            on_changes,
        )
    }

    /// Starts watching the files directly in `dir`, and not those in the folders below it: for
    /// a file that is outside every project, whose own folder may be a very large one. Batches
    /// are made as for [`ProjectWatcher::new`].
    pub fn shallow(
        dir: &Path,
        on_changes: impl Fn(Vec<PathChange>) + Send + 'static,
    ) -> Result<Self, WatchError> {
        Self::start(
            dir,
            RecursiveMode::NonRecursive,
            Strategy::of_platform(),
            on_changes,
        )
    }

    fn start(
        root: &Path,
        mode: RecursiveMode,
        strategy: Strategy,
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
        let per_folder = mode == RecursiveMode::Recursive && strategy == Strategy::PerFolder;
        watcher.watch(
            root,
            if per_folder {
                RecursiveMode::NonRecursive
            } else {
                mode
            },
        )?;
        let watcher = Arc::new(Mutex::new(watcher));
        if per_folder {
            attach(&watcher, root, root);
        }

        let root = root.to_path_buf();
        let following = per_folder.then(|| Arc::clone(&watcher));
        thread::Builder::new()
            .name("project-watcher".into())
            .spawn(move || run(&root, &rx, &on_changes, following.as_ref()))?;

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

/// Watches the folders of `within`, a folder of `root`, that the project's ignore rules do not
/// leave out, and gives back everything that is in it, which a folder that just appeared may
/// have had put in before it was watched. The rules are read from `root`, so a new `target`
/// is as ignored as the one that was there at the start.
fn attach(watcher: &Mutex<RecommendedWatcher>, root: &Path, within: &Path) -> Vec<PathBuf> {
    let toward = within.to_path_buf();
    let walk = walk::builder(root, move |entry| {
        entry.path().starts_with(&toward) || toward.starts_with(entry.path())
    })
    .build();
    let mut found = Vec::new();
    let (mut failed, mut reason) = (0_usize, None);
    for entry in walk.flatten() {
        let path = entry.path();
        if !path.starts_with(within) {
            continue;
        }
        if entry.file_type().is_some_and(|kind| kind.is_dir())
            && let Err(err) = locked(watcher).watch(path, RecursiveMode::NonRecursive)
        {
            failed += 1;
            reason = Some(err);
        }
        if path != within {
            found.push(path.to_path_buf());
        }
    }
    if let Some(err) = reason {
        tracing::warn!(
            folders = failed,
            %err,
            "some folders are not watched; the system may allow no more watches"
        );
    }
    found
}

/// The folders an event says came into being, by being made or moved in.
fn new_folders(event: &Event) -> Vec<PathBuf> {
    let paths = match event.kind {
        EventKind::Create(_)
        | EventKind::Modify(ModifyKind::Name(RenameMode::To | RenameMode::Any)) => {
            event.paths.as_slice()
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            event.paths.get(1..).unwrap_or_default()
        }
        _ => return Vec::new(),
    };
    paths
        .iter()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()))
        .cloned()
        .collect()
}

fn run(
    root: &Path,
    rx: &mpsc::Receiver<Message>,
    on_changes: &impl Fn(Vec<PathChange>),
    following: Option<&SharedWatcher>,
) {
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
                if let Some(watcher) = following {
                    for folder in new_folders(&event) {
                        for path in attach(watcher, root, &folder) {
                            pending.record(path, ChangeKind::Created);
                        }
                    }
                }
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
    batch: ChangeBatch,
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
        self.batch.record(path, kind);
    }

    fn is_empty(&self) -> bool {
        self.batch.is_empty()
    }

    fn drain(&mut self) -> Vec<PathChange> {
        self.batch
            .take()
            .into_iter()
            // Writing a file also touches its directory; consumers only care
            // about the file.
            .filter(|change| !(change.kind == ChangeKind::Modified && change.path.is_dir()))
            .collect()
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

    // FSEvents folds what happened to a path in a moment into one event and keeps reporting a
    // file as created for a while after it was made, so a removal can come as a creation or a
    // change. There the file system decides; elsewhere the event says what happened.
    if cfg!(target_os = "macos") {
        match event.kind {
            EventKind::Access(_) => return Vec::new(),
            EventKind::Create(_) | EventKind::Remove(_) => {
                return by_existence(ChangeKind::Created);
            }
            EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_) | ModifyKind::Any) => {
                return by_existence(ChangeKind::Modified);
            }
            _ => {}
        }
    }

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

    /// What the rewrite of a file that was made a moment before is reported as. `FSEvents` goes on
    /// saying that a file was created for a while after it was, whatever is done to it since, so
    /// there it is a creation that was changed; the file is as much in need of a look.
    const REWRITTEN: &[ChangeKind] = if cfg!(target_os = "macos") {
        &[ChangeKind::Created, ChangeKind::Modified]
    } else {
        &[ChangeKind::Modified]
    };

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

    /// Takes in the batches that are still coming for what was done before, so that the one
    /// waited for next is for what is done next.
    fn settle(rx: &mpsc::Receiver<Vec<PathChange>>) {
        while rx.recv_timeout(Duration::from_millis(700)).is_ok() {}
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

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_that_is_gone_is_removed_whatever_the_event_says() {
        let dir = TempDir::new().expect("temp dir");
        let gone = dir.path().join("gone.txt");
        for kind in [
            EventKind::Create(CreateKind::File),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
        ] {
            assert_eq!(
                classify(&event(kind, &[&gone])),
                [(gone.clone(), ChangeKind::Removed)]
            );
        }
        let back = dir.path().join("back.txt");
        fs::write(&back, "x").expect("write");
        assert_eq!(
            classify(&event(EventKind::Remove(RemoveKind::File), &[&back])),
            [(back, ChangeKind::Created)]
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
        fs::write(&transient, "x").expect("write");
        coalescer.absorb(
            root,
            &event(EventKind::Create(CreateKind::File), &[&transient]),
        );
        fs::remove_file(&transient).expect("remove");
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

        settle(&rx);
        fs::write(&file, "two, longer").expect("rewrite");
        wait_for(&rx, |batch| has(batch, &file, REWRITTEN));

        fs::remove_file(&file).expect("remove");
        wait_for(&rx, |batch| has(batch, &file, &[ChangeKind::Removed]));
    }

    #[test]
    fn a_shallow_watcher_reports_the_files_of_its_folder_and_not_those_below() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::create_dir(root.join("sub")).expect("create dir");
        let (tx, rx) = mpsc::channel();
        let _watcher = ProjectWatcher::shallow(root, move |batch| {
            let _ = tx.send(batch);
        })
        .expect("watcher starts");
        let below = root.join("sub").join("deep.txt");
        let here = root.join("here.txt");

        fs::write(&below, "x").expect("write");
        fs::write(&here, "x").expect("write");

        let mut seen = Vec::new();
        wait_for(&rx, |batch| {
            seen.extend(batch.iter().map(|change| change.path.clone()));
            has(batch, &here, &[ChangeKind::Created, ChangeKind::Modified])
        });
        assert!(!seen.contains(&below), "{seen:?}");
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

    /// A watcher that watches by folder, as Linux's does, whatever system this is.
    fn per_folder(
        root: &Path,
        tx: mpsc::Sender<Vec<PathChange>>,
    ) -> Result<ProjectWatcher, WatchError> {
        ProjectWatcher::start(
            root,
            RecursiveMode::Recursive,
            Strategy::PerFolder,
            move |batch| {
                let _ = tx.send(batch);
            },
        )
    }

    #[test]
    fn a_watcher_by_folder_reports_the_files_of_folders_made_after_it_started() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::create_dir_all(root.join("old").join("inner")).expect("create dirs");
        let (tx, rx) = mpsc::channel();
        let _watcher = per_folder(root, tx).expect("watcher starts");
        let old = root.join("old").join("inner").join("a.txt");
        let fresh = root.join("fresh").join("deeper").join("b.txt");

        fs::write(&old, "x").expect("write");
        wait_for(&rx, |batch| {
            has(batch, &old, &[ChangeKind::Created, ChangeKind::Modified])
        });

        // The file is written as soon as its folders are made, before the watcher can have
        // attached to them: it is found by looking inside the new folder.
        fs::create_dir_all(fresh.parent().expect("a folder")).expect("create dirs");
        fs::write(&fresh, "x").expect("write");
        wait_for(&rx, |batch| {
            has(batch, &fresh, &[ChangeKind::Created, ChangeKind::Modified])
        });

        settle(&rx);
        fs::write(&fresh, "changed, and longer").expect("rewrite");
        wait_for(&rx, |batch| has(batch, &fresh, REWRITTEN));
    }

    #[test]
    fn a_watcher_by_folder_leaves_ignored_folders_alone() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::write(root.join(".gitignore"), "skipped/\n").expect("write");
        fs::create_dir_all(root.join("skipped").join("deep")).expect("create dirs");
        fs::create_dir(root.join("kept")).expect("create dir");
        let (tx, rx) = mpsc::channel();
        let _watcher = per_folder(root, tx).expect("watcher starts");
        let hidden = root.join("skipped").join("deep").join("a.txt");
        let seen_file = root.join("kept").join("b.txt");

        fs::write(&hidden, "x").expect("write");
        fs::write(&seen_file, "x").expect("write");

        let mut seen = Vec::new();
        wait_for(&rx, |batch| {
            seen.extend(batch.iter().map(|change| change.path.clone()));
            has(
                batch,
                &seen_file,
                &[ChangeKind::Created, ChangeKind::Modified],
            )
        });
        assert!(!seen.contains(&hidden), "{seen:?}");
    }

    #[test]
    fn a_watcher_by_folder_does_not_watch_an_ignored_folder_that_appears() {
        let dir = TempDir::new().expect("temp dir");
        let root = dir.path();
        fs::write(root.join(".gitignore"), "target/\n").expect("write");
        let (tx, rx) = mpsc::channel();
        let _watcher = per_folder(root, tx).expect("watcher starts");
        let ignored = root.join("target").join("out.txt");
        let seen_file = root.join("here.txt");

        fs::create_dir(root.join("target")).expect("create dir");
        // Long enough for the watcher to have looked at the new folder.
        thread::sleep(Duration::from_millis(400));
        fs::write(&ignored, "x").expect("write");
        fs::write(&seen_file, "x").expect("write");

        let mut seen = Vec::new();
        wait_for(&rx, |batch| {
            seen.extend(batch.iter().map(|change| change.path.clone()));
            has(
                batch,
                &seen_file,
                &[ChangeKind::Created, ChangeKind::Modified],
            )
        });
        assert!(!seen.contains(&ignored), "{seen:?}");
    }

    #[test]
    fn folders_come_from_events_of_making_and_moving_in() {
        let dir = TempDir::new().expect("temp dir");
        let folder = dir.path().join("new");
        let file = dir.path().join("file.txt");
        let gone = dir.path().join("gone");
        fs::create_dir(&folder).expect("create dir");
        fs::write(&file, "x").expect("write");

        let made = event(EventKind::Create(CreateKind::Folder), &[&folder, &file]);
        assert_eq!(new_folders(&made), std::slice::from_ref(&folder));
        let moved_in = event(
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
            &[&gone, &folder],
        );
        assert_eq!(new_folders(&moved_in), std::slice::from_ref(&folder));
        // The folder it left is not new, and neither is a change of data or one that removes.
        let moved_out = event(
            EventKind::Modify(ModifyKind::Name(RenameMode::From)),
            &[&folder],
        );
        assert_eq!(new_folders(&moved_out), Vec::<PathBuf>::new());
        let removed = event(EventKind::Remove(RemoveKind::Folder), &[&gone]);
        assert_eq!(new_folders(&removed), Vec::<PathBuf>::new());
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
