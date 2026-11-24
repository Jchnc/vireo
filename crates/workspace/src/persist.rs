//! Writing the small files kept between runs, off the UI thread.
//!
//! One thread writes them, each through a temporary file that replaces the
//! target. A file asked for again before an earlier request was written is
//! written once, with what the latest request says, so a later write never
//! loses to an earlier one. [`run`] queues other work that touches the disk,
//! such as keeping a snapshot, behind the writes asked for before it and
//! without ever merging with another job. [`flush`] waits for the queue to
//! empty, for the moment a window closes.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How long [`flush`] waits for the disk before giving up on a close.
const FLUSH_LIMIT: Duration = Duration::from_secs(2);

/// Produces the contents of a file when its turn comes, so serializing
/// happens off the UI thread as well.
type Render = Box<dyn FnOnce() -> io::Result<Vec<u8>> + Send>;

/// Work that touches the disk and runs on its own, see [`run`].
type Task = Box<dyn FnOnce() + Send>;

/// One request in the queue.
enum Job {
    Write(PathBuf, Render),
    Run(Task),
}

#[derive(Default)]
struct Queue {
    /// Requests, oldest first, with one write per path.
    pending: VecDeque<Job>,
    /// Whether a file is being written right now.
    busy: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    /// Signals a new request, a finished write or the end of the queue.
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The queue of files to write and the thread that writes them.
pub(crate) struct Writer {
    shared: Arc<Shared>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("persist".into())
            .spawn(move || work(&worker))
            .expect("the operating system starts a thread");
        Self { shared }
    }

    /// Queues `path` to be written with what `render` returns. Replaces a
    /// request for the same path that has not started yet.
    pub(crate) fn write(
        &self,
        path: PathBuf,
        render: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static,
    ) {
        let mut queue = self.shared.lock();
        let render: Render = Box::new(render);
        let queued = queue.pending.iter_mut().find_map(|job| match job {
            Job::Write(queued, slot) if *queued == path => Some(slot),
            _ => None,
        });
        match queued {
            Some(slot) => *slot = render,
            None => queue.pending.push_back(Job::Write(path, render)),
        }
        self.shared.changed.notify_all();
    }

    /// Queues `job` behind everything asked for so far. Unlike a write it
    /// is never replaced by a later request.
    pub(crate) fn run(&self, job: impl FnOnce() + Send + 'static) {
        self.shared
            .lock()
            .pending
            .push_back(Job::Run(Box::new(job)));
        self.shared.changed.notify_all();
    }

    /// Waits until everything asked for so far is on disk, for at most
    /// [`FLUSH_LIMIT`].
    pub(crate) fn flush(&self) {
        let deadline = Instant::now() + FLUSH_LIMIT;
        let mut queue = self.shared.lock();
        while !queue.pending.is_empty() || queue.busy {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                tracing::warn!("gave up waiting for files to be written");
                return;
            };
            queue = self
                .shared
                .changed
                .wait_timeout(queue, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

/// Writes the queue, oldest request first, until the writer is dropped.
fn work(shared: &Shared) {
    loop {
        let job = {
            let mut queue = shared.lock();
            loop {
                if let Some(job) = queue.pending.pop_front() {
                    queue.busy = true;
                    break job;
                }
                if queue.closed {
                    return;
                }
                queue = shared
                    .changed
                    .wait(queue)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        match job {
            Job::Write(path, render) => {
                if let Err(err) = render().and_then(|contents| store(&path, &contents)) {
                    tracing::warn!(path = %path.display(), "cannot write the file: {err}");
                }
            }
            Job::Run(task) => task(),
        }
        shared.lock().busy = false;
        shared.changed.notify_all();
    }
}

fn store(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    vireo_fs::write_atomic(path, contents)
}

static WRITER: OnceLock<Writer> = OnceLock::new();

/// Queues `path` on the writer every window shares.
pub(crate) fn write(path: PathBuf, render: impl FnOnce() -> io::Result<Vec<u8>> + Send + 'static) {
    WRITER.get_or_init(Writer::new).write(path, render);
}

/// Queues `job` on the writer every window shares.
pub(crate) fn run(job: impl FnOnce() + Send + 'static) {
    WRITER.get_or_init(Writer::new).run(job);
}

/// Waits for the files queued so far to be written.
pub(crate) fn flush() {
    if let Some(writer) = WRITER.get() {
        writer.flush();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use tempfile::TempDir;

    use super::*;

    /// Median of `SAMPLES` runs of `run`.
    fn median(mut run: impl FnMut()) -> Duration {
        const SAMPLES: usize = 15;
        let mut times: Vec<Duration> = (0..SAMPLES)
            .map(|_| {
                let start = Instant::now();
                run();
                start.elapsed()
            })
            .collect();
        times.sort();
        times[SAMPLES / 2]
    }

    /// What the UI thread pays: writing a session file in place against
    /// asking the writer to, and the stats a burst of file changes made.
    /// Run with `--ignored --nocapture`.
    #[test]
    #[ignore = "timing report"]
    fn timing_of_writes_and_stats() {
        let dir = TempDir::new().expect("temp dir");
        let json = "x".repeat(2000);
        let target = dir.path().join("session.json");
        let in_place = median(|| {
            std::fs::create_dir_all(dir.path()).expect("folder");
            std::fs::write(&target, &json).expect("written");
        });
        println!(
            "{:<58} {in_place:>12.2?}",
            "write a 2 KB file on the calling thread"
        );

        let writer = Writer::new();
        let queued = median(|| {
            let json = json.clone();
            writer.write(target.clone(), move || Ok(json.into_bytes()));
        });
        writer.flush();
        println!(
            "{:<58} {queued:>12.2?}",
            "ask the writer to write the same file"
        );

        let files: Vec<PathBuf> = (0..5000)
            .map(|n| {
                let file = dir.path().join(format!("f{n}"));
                std::fs::write(&file, "").expect("written");
                file
            })
            .collect();
        let stats = median(|| {
            for file in &files {
                std::hint::black_box(file.exists());
            }
        });
        println!(
            "{:<58} {stats:>12.2?}",
            "stat 5,000 changed paths, now in the background"
        );
    }

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).expect("written")
    }

    fn contents(text: &'static str) -> impl FnOnce() -> io::Result<Vec<u8>> + Send {
        move || Ok(text.as_bytes().to_vec())
    }

    #[test]
    fn a_file_is_written_with_its_folders_and_nothing_else_is_left() {
        let dir = TempDir::new().expect("temp dir");
        let writer = Writer::new();
        let path = dir.path().join("config").join("session.json");
        writer.write(path.clone(), contents("{}"));
        writer.flush();
        assert_eq!(text(&path), "{}");
        let names: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("listing")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert_eq!(names, ["session.json"]);
    }

    #[test]
    fn the_latest_request_for_a_path_wins_and_others_keep_their_order() {
        let dir = TempDir::new().expect("temp dir");
        let writer = Writer::new();
        let (hold, release) = mpsc::channel::<()>();
        let (started, running) = mpsc::channel::<()>();
        let first = dir.path().join("first");
        // Keeps the thread busy while the rest queue up behind it.
        writer.write(first.clone(), move || {
            started.send(()).expect("the test listens");
            release.recv().expect("the test releases");
            Ok(b"first".to_vec())
        });
        running.recv().expect("the write starts");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        writer.write(a.clone(), contents("old"));
        writer.write(b.clone(), contents("b"));
        writer.write(a.clone(), contents("new"));
        assert_eq!(writer.shared.lock().pending.len(), 2);
        hold.send(()).expect("the write waits");
        writer.flush();
        assert_eq!(
            (text(&first), text(&a), text(&b)),
            ("first".into(), "new".into(), "b".into())
        );
    }

    #[test]
    fn a_write_that_fails_does_not_stop_the_ones_after_it() {
        let dir = TempDir::new().expect("temp dir");
        let writer = Writer::new();
        let ok = dir.path().join("ok");
        writer.write(dir.path().join("bad"), || Err(io::Error::other("no")));
        writer.write(ok.clone(), contents("fine"));
        writer.flush();
        assert_eq!(text(&ok), "fine");
        assert!(!dir.path().join("bad").exists());
    }

    #[test]
    fn jobs_run_in_order_with_the_writes_and_are_never_merged() {
        let dir = TempDir::new().expect("temp dir");
        let writer = Writer::new();
        let (order, seen) = mpsc::channel::<&'static str>();
        let path = dir.path().join("file");
        let (first, second) = (order.clone(), order.clone());
        writer.run(move || first.send("first").expect("the test listens"));
        let record = order.clone();
        writer.write(path.clone(), move || {
            record.send("write").expect("the test listens");
            Ok(b"x".to_vec())
        });
        writer.run(move || second.send("second").expect("the test listens"));
        writer.flush();
        drop(order);
        assert_eq!(
            seen.iter().collect::<Vec<_>>(),
            ["first", "write", "second"]
        );
        assert_eq!(text(&path), "x");
    }

    #[test]
    fn flushing_waits_for_a_write_in_flight() {
        let dir = TempDir::new().expect("temp dir");
        let writer = Writer::new();
        let path = dir.path().join("slow");
        writer.write(path.clone(), || {
            thread::sleep(Duration::from_millis(100));
            Ok(b"done".to_vec())
        });
        writer.flush();
        assert_eq!(text(&path), "done");
    }
}
