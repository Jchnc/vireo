//! Noticing changes made on the host by other programs.
//!
//! Where the host has `inotifywait` (the `inotify-tools` package), it is
//! started once for the whole folder and its events are streamed back, so
//! changes show up within a fraction of a second. Without it, or when it
//! cannot start (usually the host's limit on watches is too low for the
//! tree), the watcher polls instead: every few seconds it looks at the
//! modification time of the files the editor has open and at the listing of
//! the folders the explorer shows. Polling slows down while nothing changes
//! and speeds up again after a change.
//!
//! Both feed the same [`PathChange`] batches a local watcher delivers, so
//! the rest of the application does not care how a change was noticed.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use futures::executor::block_on;
use futures::future::join_all;
use vireo_fs::{ChangeBatch, ChangeKind, FileKind, Fs, PathChange};

use crate::exec::{CommandRunner, ExecEvent, Wait};
use crate::fs::TEMPORARY_MARKER;
use crate::paths;
use crate::shell::{posix, quote};

/// Quiet time after the last event before a batch is delivered.
const QUIET_PERIOD: Duration = Duration::from_millis(150);
/// Longest a batch is held back while events keep arriving.
const MAX_DELAY: Duration = Duration::from_millis(750);
/// How often the threads look at whether they should stop.
const TICK: Duration = Duration::from_millis(100);
/// How long the probe for `inotifywait` may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(30);
/// An `inotifywait` that ends sooner than this after starting could not
/// watch the folder.
const STARTUP: Duration = Duration::from_secs(10);
/// Failures in a row after which the watcher polls instead.
const MAX_RESTARTS: u32 = 3;
/// The most files and folders polled at once, to keep a tick short.
const MAX_POLLED: usize = 100;
/// Exit code the scripts use when the folder cannot be entered.
const NO_SUCH_FOLDER: u32 = 3;

/// What polling looks at, which the application keeps up to date as tabs
/// open and folders expand. Cloning shares the same targets.
#[derive(Debug, Clone, Default)]
pub struct WatchTargets {
    inner: Arc<Mutex<Targets>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Targets {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl WatchTargets {
    /// Replaces the open files and the expanded folders. Returns whether
    /// that changed anything.
    pub fn set(&self, mut files: Vec<PathBuf>, mut dirs: Vec<PathBuf>) -> bool {
        files.sort();
        files.dedup();
        dirs.sort();
        dirs.dedup();
        let new = Targets { files, dirs };
        let mut current = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *current != new;
        *current = new;
        changed
    }

    fn get(&self) -> Targets {
        self.inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// How fast polling goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollPace {
    /// The wait after a change, and when polling starts.
    pub fastest: Duration,
    /// The longest wait, reached after changes stop for a while.
    pub slowest: Duration,
}

impl Default for PollPace {
    fn default() -> Self {
        Self {
            fastest: Duration::from_secs(2),
            slowest: Duration::from_secs(20),
        }
    }
}

impl PollPace {
    /// The wait after one that found nothing: half again as long, up to the
    /// slowest.
    fn slower(self, wait: Duration) -> Duration {
        (wait + wait / 2).min(self.slowest)
    }
}

/// Where and how a folder is watched.
pub struct WatchConfig {
    /// Starts `inotifywait`.
    pub runner: Arc<dyn CommandRunner>,
    /// Looks at files when polling.
    pub fs: Arc<dyn Fs>,
    /// The virtual directory standing for the host's `/`.
    pub fs_root: PathBuf,
    /// The watched folder as a path on the host.
    pub root: String,
    /// What polling looks at.
    pub targets: WatchTargets,
    /// How fast polling goes.
    pub pace: PollPace,
}

/// Watches a folder of a host until dropped. Changes are delivered, in
/// batches with one net change per path, to the function given at start; it
/// runs on the watcher's own thread.
pub struct RemoteWatcher {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl RemoteWatcher {
    /// Starts watching; the first check for `inotifywait` happens on the
    /// new thread, so this returns at once.
    ///
    /// # Errors
    /// The thread could not be started.
    pub fn start(
        config: WatchConfig,
        on_changes: impl Fn(Vec<PathChange>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let watcher = Watcher {
            config,
            stop: Arc::clone(&stop),
            on_changes: Box::new(on_changes),
        };
        let thread = thread::Builder::new()
            .name("remote-watcher".into())
            .spawn(move || watcher.run())?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for RemoteWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The thread notices within a tick; it is not waited for, since a
        // poll in flight may take as long as the network does.
        drop(self.thread.take());
    }
}

struct Watcher {
    config: WatchConfig,
    stop: Arc<AtomicBool>,
    on_changes: Box<dyn Fn(Vec<PathChange>) + Send>,
}

impl Watcher {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn run(&self) {
        // A connection for files only never starts `inotifywait`; it polls.
        if self.config.runner.allows_exec()
            && self.has_inotify()
            && self.run_inotify() == Ended::Stopped
        {
            return;
        }
        self.run_polling();
    }

    fn has_inotify(&self) -> bool {
        let found = self
            .config
            .runner
            .stream(&posix("command -v inotifywait >/dev/null 2>&1 && echo yes"))
            .collect(PROBE_TIMEOUT);
        found.is_some_and(|output| output.stdout_text().trim() == "yes")
    }

    fn deliver(&self, changes: Vec<PathChange>) {
        if !changes.is_empty() && !self.stopped() {
            (self.on_changes)(changes);
        }
    }

    /// Streams events from `inotifywait` until stopped. Gives up, so that
    /// polling can take over, when it keeps failing right after starting.
    fn run_inotify(&self) -> Ended {
        let command = inotify_command(&self.config.root);
        let mut failures = 0;
        while failures < MAX_RESTARTS {
            let started = Instant::now();
            let ended = self.stream_events(&command);
            if ended == Ended::Stopped {
                return ended;
            }
            if started.elapsed() < STARTUP {
                failures += 1;
            } else {
                failures = 0;
            }
            // A pause before starting again, which also ends it promptly.
            let wake = Instant::now() + Duration::from_secs(1);
            while Instant::now() < wake && !self.stopped() {
                thread::sleep(TICK);
            }
            if self.stopped() {
                return Ended::Stopped;
            }
        }
        tracing::info!(root = %self.config.root, "inotifywait is not usable, polling instead");
        Ended::Failed
    }

    fn stream_events(&self, command: &str) -> Ended {
        let stream = self.config.runner.stream(command);
        let mut lines = Vec::new();
        let mut pending = ChangeBatch::default();
        let mut batch_started: Option<Instant> = None;
        let mut last_event = Instant::now();
        loop {
            if self.stopped() {
                return Ended::Stopped;
            }
            match stream.next(TICK) {
                Ok(ExecEvent::Stdout(data)) => {
                    split_lines(&mut lines, &data, |line| {
                        if let Some((path, kind)) = parse_event(line)
                            && let Some(local) = self.local_path(&path)
                        {
                            pending.record(local, kind);
                        }
                    });
                    last_event = Instant::now();
                    if !pending.is_empty() {
                        batch_started.get_or_insert(last_event);
                    }
                }
                Ok(ExecEvent::Stderr(data)) => {
                    tracing::debug!(message = %String::from_utf8_lossy(&data).trim(), "inotifywait");
                }
                Ok(ExecEvent::Exit(_)) | Err(Wait::Quiet) => {}
                Err(Wait::Finished) => {
                    self.deliver(pending.take());
                    return Ended::Failed;
                }
            }
            let due = batch_started.is_some_and(|started| {
                last_event.elapsed() >= QUIET_PERIOD || started.elapsed() >= MAX_DELAY
            });
            if due {
                batch_started = None;
                self.deliver(pending.take());
            }
        }
    }

    /// The virtual path of a path reported by the host, when it is inside
    /// the watched folder.
    fn local_path(&self, remote: &str) -> Option<PathBuf> {
        let below = remote
            .strip_prefix(self.config.root.trim_end_matches('/'))
            .and_then(|rest| rest.strip_prefix('/'));
        let inside = remote == self.config.root
            || below.is_some_and(|rest| paths::is_relative_path(rest.trim_end_matches('/')));
        inside.then(|| paths::to_local(&self.config.fs_root, remote))
    }

    fn run_polling(&self) {
        let pace = self.config.pace;
        let mut poller = Poller::default();
        let mut wait = pace.fastest;
        loop {
            let wake = Instant::now() + wait;
            while Instant::now() < wake {
                if self.stopped() {
                    return;
                }
                thread::sleep(TICK.min(wait));
            }
            let changes = poller.poll(&*self.config.fs, &self.config.targets.get());
            wait = if changes.is_empty() {
                pace.slower(wait)
            } else {
                pace.fastest
            };
            self.deliver(changes);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The watcher was dropped.
    Stopped,
    /// `inotifywait` could not keep watching.
    Failed,
}

/// The command that reports changes below `root`, one per line as
/// `EVENTS|path`; events such as `CREATE,ISDIR` never contain a bar, while
/// paths may. Version control and build output folders are left out, which
/// keeps the host's watch limit from running out on big trees.
pub(crate) fn inotify_command(root: &str) -> String {
    let exclude = r"(^|/)(\.git|node_modules|target)(/|$)";
    posix(&format!(
        "cd {root} || exit {NO_SUCH_FOLDER}; exec inotifywait --monitor --recursive --quiet \
         --event modify,create,delete,move --exclude {exclude} --format {format} {root}",
        root = quote(root),
        exclude = quote(exclude),
        format = quote("%e|%w%f"),
    ))
}

/// What one `inotifywait` line says. A move reports two lines, one per
/// path, so it needs no special case.
pub(crate) fn parse_event(line: &[u8]) -> Option<(String, ChangeKind)> {
    let line = String::from_utf8_lossy(line);
    let (events, path) = line.split_once('|')?;
    let mut kind = None;
    for event in events.split(',') {
        kind = match event {
            "CREATE" | "MOVED_TO" => Some(ChangeKind::Created),
            "DELETE" | "DELETE_SELF" | "MOVED_FROM" | "MOVE_SELF" => Some(ChangeKind::Removed),
            "MODIFY" | "CLOSE_WRITE" | "ATTRIB" => kind.or(Some(ChangeKind::Modified)),
            _ => kind,
        };
    }
    let path = path.trim_end_matches('/');
    kind.filter(|_| !path.is_empty() && !path.contains(TEMPORARY_MARKER))
        .map(|kind| (path.to_owned(), kind))
}

/// Feeds the lines completed by `data` to `each`, keeping a trailing
/// partial line in `pending`.
fn split_lines(pending: &mut Vec<u8>, data: &[u8], mut each: impl FnMut(&[u8])) {
    pending.extend_from_slice(data);
    while let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
        let rest = pending.split_off(end + 1);
        pending.pop();
        each(pending);
        *pending = rest;
    }
}

/// What the last look at a file found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

/// Remembers what the polled files and folders looked like.
#[derive(Default)]
struct Poller {
    /// `None` is a file that was not there.
    files: HashMap<PathBuf, Option<Stamp>>,
    /// The names in a folder; `None` is a folder that was not there.
    dirs: HashMap<PathBuf, Option<BTreeMap<String, FileKind>>>,
}

impl Poller {
    /// Looks at the targets and returns what differs from the last look.
    /// Targets seen for the first time only set the baseline.
    fn poll(&mut self, fs: &dyn Fs, targets: &Targets) -> Vec<PathChange> {
        let files: Vec<_> = targets.files.iter().take(MAX_POLLED).collect();
        let dirs: Vec<_> = targets.dirs.iter().take(MAX_POLLED).collect();
        let (stamps, listings) = block_on(async {
            futures::join!(
                join_all(files.iter().map(|path| stamp(fs, path))),
                join_all(dirs.iter().map(|path| list(fs, path))),
            )
        });

        let mut batch = ChangeBatch::default();
        let mut seen_files = HashMap::new();
        for (path, now) in files.into_iter().zip(stamps) {
            let Some(now) = now else {
                // Could not look: keep what was known.
                if let Some(old) = self.files.get(path) {
                    seen_files.insert(path.clone(), *old);
                }
                continue;
            };
            if let Some(old) = self.files.get(path) {
                match (old, &now) {
                    (Some(old), Some(new)) if old != new => {
                        batch.record(path.clone(), ChangeKind::Modified);
                    }
                    (Some(_), None) => batch.record(path.clone(), ChangeKind::Removed),
                    (None, Some(_)) => batch.record(path.clone(), ChangeKind::Created),
                    _ => {}
                }
            }
            seen_files.insert(path.clone(), now);
        }
        self.files = seen_files;

        let mut seen_dirs = HashMap::new();
        for (path, now) in dirs.into_iter().zip(listings) {
            let Some(now) = now else {
                if let Some(old) = self.dirs.get(path) {
                    seen_dirs.insert(path.clone(), old.clone());
                }
                continue;
            };
            if let Some(old) = self.dirs.get(path) {
                record_listing_changes(&mut batch, path, old.as_ref(), now.as_ref());
            }
            seen_dirs.insert(path.clone(), now);
        }
        self.dirs = seen_dirs;
        batch.take()
    }
}

fn record_listing_changes(
    batch: &mut ChangeBatch,
    dir: &Path,
    old: Option<&BTreeMap<String, FileKind>>,
    new: Option<&BTreeMap<String, FileKind>>,
) {
    let empty = BTreeMap::new();
    let (old_names, new_names) = (old.unwrap_or(&empty), new.unwrap_or(&empty));
    for name in new_names
        .keys()
        .filter(|name| !old_names.contains_key(*name))
    {
        batch.record(dir.join(name), ChangeKind::Created);
    }
    for name in old_names
        .keys()
        .filter(|name| !new_names.contains_key(*name))
    {
        batch.record(dir.join(name), ChangeKind::Removed);
    }
    // A folder that vanished is reported itself, so that what was cached of
    // its subtree is dropped.
    if old.is_some() && new.is_none() {
        batch.record(dir.to_path_buf(), ChangeKind::Removed);
    }
}

/// `Some(None)` for a file that is not there, `None` when it could not be
/// looked at.
async fn stamp(fs: &dyn Fs, path: &Path) -> Option<Option<Stamp>> {
    match fs.metadata(path).await {
        Ok(metadata) => Some(Some(Stamp {
            len: metadata.len,
            modified: metadata.modified,
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// `Some(None)` for a folder that is not there, `None` when it could not be
/// listed.
async fn list(fs: &dyn Fs, path: &Path) -> Option<Option<BTreeMap<String, FileKind>>> {
    match fs.read_dir(path).await {
        Ok(entries) => Some(Some(
            entries
                .into_iter()
                .filter(|entry| !entry.name.contains(TEMPORARY_MARKER))
                .map(|entry| (entry.name, entry.kind))
                .collect(),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
