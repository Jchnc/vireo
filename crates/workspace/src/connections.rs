//! The saved connections of the user, kept in `connections.json` in the
//! configuration folder and shared by every window.
//!
//! The list is read when first needed, and every change is written at once,
//! off the interface thread, so a window that closes or crashes a moment later
//! has lost nothing. A file that cannot be understood is never written over:
//! the list stays empty for the run and says why, so that what is in the file
//! can still be mended or moved by hand.
//!
//! Windows of this run share the list. Another run of Vireo, or a person with
//! an editor, may change the file meanwhile: [`watch`] notices that without
//! looking at the disk over and over, and every window lists the connections
//! anew.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use vireo_remote::{Connections, KeyringStore, LoadError, Vault};
use vireo_ui::gpui::{App, AppContext as _, Context, Global, Subscription};

use crate::persist;

const FILE: &str = "connections.json";

/// How long the file is left alone after it changed, so that a write that takes several steps
/// is read once, when it is done.
const SETTLE: Duration = Duration::from_millis(150);

/// How many of its latest writes this run remembers, to tell them from another program's.
const REMEMBERED_WRITES: usize = 8;

/// What the file held when it was read.
#[derive(Debug, Default)]
struct Shared {
    connections: Connections,
    /// What to tell the user about the file, if anything was off.
    notice: Option<String>,
    /// Whether changes may be written. A file this version cannot read is left
    /// as it is.
    writable: bool,
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();

/// Counts the changes, so that a view in another window can tell that the list
/// is not the one it drew.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn path() -> Option<PathBuf> {
    vireo_platform::config_dir().map(|dir| dir.join(FILE))
}

fn shared() -> MutexGuard<'static, Shared> {
    SHARED
        .get_or_init(|| Mutex::new(path().map_or_else(Shared::default, |path| read(&path))))
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// What the file at `path` holds, which is nothing when there is none.
fn read(path: &Path) -> Shared {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Shared {
                writable: true,
                ..Shared::default()
            };
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), "cannot read the saved connections: {error}");
            return Shared {
                notice: Some(format!("The saved connections could not be read: {error}")),
                ..Shared::default()
            };
        }
    };
    from_text(&text)
}

/// What the text of the file holds.
fn from_text(text: &str) -> Shared {
    match Connections::parse(text) {
        Ok(loaded) => Shared {
            connections: loaded.connections,
            notice: (!loaded.skipped.is_empty()).then(|| {
                format!(
                    "{} saved connection(s) could not be read and are left out: {}",
                    loaded.skipped.len(),
                    loaded.skipped.join("; ")
                )
            }),
            writable: true,
        },
        Err(error) => {
            tracing::warn!("ignoring the saved connections: {error}");
            Shared {
                notice: Some(match error {
                    LoadError::Newer(_) | LoadError::Damaged(_) => {
                        format!("{error}. It is left as it is.")
                    }
                }),
                ..Shared::default()
            }
        }
    }
}

/// Looks at the saved connections.
pub(crate) fn with<R>(look: impl FnOnce(&Connections) -> R) -> R {
    look(&shared().connections)
}

/// Changes the saved connections and writes them. Nothing changes, and `None`
/// is the answer, while the file on disk is one this version must not write
/// over.
pub(crate) fn change<R>(edit: impl FnOnce(&mut Connections) -> R) -> Option<R> {
    let mut shared = shared();
    if !shared.writable {
        return None;
    }
    let result = edit(&mut shared.connections);
    GENERATION.fetch_add(1, Ordering::Release);
    if let Some(path) = path() {
        let connections = shared.connections.clone();
        persist::write(path, move || {
            let text = connections.to_json().map_err(io::Error::other)?;
            remember_write(&text);
            Ok(text.into_bytes())
        });
    }
    Some(result)
}

/// The texts this run wrote to the file lately. The watcher meets them again as changes of the
/// file, and must not take them for another program's: the latest of them may not be what the
/// list holds any more.
static WRITTEN: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn remember_write(text: &str) {
    let mut written = WRITTEN.lock().unwrap_or_else(PoisonError::into_inner);
    if written.len() == REMEMBERED_WRITES {
        written.pop_front();
    }
    written.push_back(text.to_owned());
}

fn is_own_write(text: &str) -> bool {
    WRITTEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|written| written == text)
}

/// Takes what another program wrote to the file, unless it is what this run wrote itself.
/// Whether the list, or what is said of the file, changed.
///
/// A file that cannot be read now keeps the list there is and shuts writing, as the first reading
/// does: whoever is mending it by hand is not written over.
fn adopt(shared: &mut Shared, text: &str) -> bool {
    if is_own_write(text) {
        return false;
    }
    let mut next = from_text(text);
    if !next.writable {
        next.connections = std::mem::take(&mut shared.connections);
    }
    let changed = next.connections != shared.connections
        || next.writable != shared.writable
        || next.notice != shared.notice;
    *shared = next;
    changed
}

/// Reads the file again after it changed; whether the saved connections are others now.
fn reload(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let changed = adopt(&mut shared(), &text);
    if changed {
        GENERATION.fetch_add(1, Ordering::Release);
    }
    changed
}

/// Keeps the watcher of the file alive.
struct Watching(#[allow(dead_code)] RecommendedWatcher);

impl Global for Watching {}

/// Watches the file of the saved connections, so that a change made by another run of Vireo is
/// listed by every window here as soon as it happens. Call once at startup.
pub(crate) fn watch(cx: &mut App) {
    let Some(path) = path() else {
        return;
    };
    let Some(folder) = path.parent().map(Path::to_path_buf) else {
        return;
    };
    let (touched, mut changes) = mpsc::unbounded::<()>();
    let watcher =
        notify::recommended_watcher(move |result: notify::Result<notify::Event>| match result {
            Ok(event) => {
                let ours = event
                    .paths
                    .iter()
                    .any(|path| path.file_name() == Some(OsStr::new(FILE)));
                if ours && !matches!(event.kind, EventKind::Access(_)) {
                    let _ = touched.unbounded_send(());
                }
            }
            Err(error) => tracing::debug!(%error, "the saved connections are not watched"),
        })
        .and_then(|mut watcher| {
            watcher.watch(&folder, RecursiveMode::NonRecursive)?;
            Ok(watcher)
        });
    let watcher = match watcher {
        Ok(watcher) => watcher,
        Err(error) => {
            tracing::debug!(%error, "the saved connections are not watched");
            return;
        }
    };
    cx.set_global(Watching(watcher));
    cx.spawn(async move |cx| {
        while changes.next().await.is_some() {
            cx.background_executor().timer(SETTLE).await;
            while changes.try_recv().is_ok() {}
            let path = path.clone();
            if cx.background_spawn(async move { reload(&path) }).await {
                cx.update(announce);
            }
        }
    })
    .detach();
}

/// Set whenever the saved connections change, so that every window can list them anew: a window
/// watches for it with [`on_change`].
struct Announced;

impl Global for Announced {}

/// Tells every window that the saved connections changed.
pub(crate) fn announce(cx: &mut App) {
    cx.set_global(Announced);
}

/// Runs `then` whenever the saved connections change, in this window or another.
pub(crate) fn on_change<T: 'static>(
    cx: &mut Context<T>,
    then: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> Subscription {
    cx.observe_global::<Announced>(then)
}

/// How many changes were made in this run, by any window.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// What to tell the user about the file of connections, if anything.
pub(crate) fn notice() -> Option<String> {
    shared().notice.clone()
}

/// Whether changes can be saved.
pub(crate) fn writable() -> bool {
    shared().writable
}

/// The keychain the secrets of the connections are kept in.
pub(crate) fn vault() -> Vault {
    Vault::new(Arc::new(KeyringStore))
}

/// Seconds since the epoch, for noting when a connection was used.
pub(crate) fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use vireo_remote::Connection;

    use super::*;

    fn text_of(names: &[&str]) -> String {
        let mut connections = Connections::default();
        for name in names {
            connections.insert(Connection {
                name: (*name).into(),
                host: format!("{name}.example.com"),
                user: "ana".into(),
                ..Connection::default()
            });
        }
        connections.to_json().expect("serializes")
    }

    #[test]
    fn what_another_program_wrote_replaces_the_list() {
        let mut shared = Shared {
            writable: true,
            ..Shared::default()
        };
        let one = text_of(&["adopted-one"]);
        assert!(adopt(&mut shared, &one));
        assert_eq!(shared.connections.all().len(), 1);
        // The same text again changes nothing.
        assert!(!adopt(&mut shared, &one));
        assert!(adopt(
            &mut shared,
            &text_of(&["adopted-one", "adopted-two"])
        ));
        assert_eq!(shared.connections.all().len(), 2);
    }

    #[test]
    fn what_this_run_wrote_itself_is_not_taken_for_a_change() {
        let own = text_of(&["own-write"]);
        remember_write(&own);
        let mut shared = Shared {
            writable: true,
            ..Shared::default()
        };
        // The list moved on since that write, as it does when changes come quickly.
        assert!(!adopt(&mut shared, &own));
        assert!(shared.connections.is_empty());
    }

    #[test]
    fn a_file_being_mended_keeps_the_list_and_shuts_writing_until_it_reads_again() {
        let mut shared = Shared {
            writable: true,
            ..Shared::default()
        };
        assert!(adopt(&mut shared, &text_of(&["mended-one"])));
        assert!(adopt(&mut shared, "{ not json"));
        assert_eq!(shared.connections.all().len(), 1);
        assert!(!shared.writable);
        assert!(shared.notice.is_some());
        assert!(adopt(&mut shared, &text_of(&["mended-one", "mended-two"])));
        assert!(shared.writable && shared.notice.is_none());
        assert_eq!(shared.connections.all().len(), 2);
    }

    fn saved() -> String {
        let mut connections = Connections::default();
        connections.insert(Connection {
            name: "Box".into(),
            host: "box.example.com".into(),
            user: "ana".into(),
            ..Connection::default()
        });
        connections.to_json().expect("serializes")
    }

    #[test]
    fn a_missing_file_is_an_empty_list_that_may_be_written() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let loaded = read(&dir.path().join(FILE));
        assert!(loaded.connections.is_empty() && loaded.writable && loaded.notice.is_none());
    }

    #[test]
    fn a_file_is_read_and_a_broken_entry_is_reported() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let file = dir.path().join(FILE);
        std::fs::write(&file, saved()).expect("writes");
        let loaded = read(&file);
        assert_eq!(loaded.connections.all().len(), 1);
        assert!(loaded.writable && loaded.notice.is_none());

        std::fs::write(
            &file,
            r#"{"version":1,"connections":[{"name":"ok"},{"port":"x"}]}"#,
        )
        .expect("writes");
        let loaded = read(&file);
        assert_eq!(loaded.connections.all().len(), 1);
        assert!(loaded.writable);
        assert!(
            loaded
                .notice
                .is_some_and(|notice| notice.contains("left out"))
        );
    }

    #[test]
    fn a_file_this_version_cannot_read_is_never_written_over() {
        let dir = tempfile::tempdir().expect("a temp folder");
        let file = dir.path().join(FILE);
        for text in [r#"{"version":9,"connections":[]}"#, "{ not json"] {
            std::fs::write(&file, text).expect("writes");
            let loaded = read(&file);
            assert!(!loaded.writable, "{text}");
            assert!(loaded.connections.is_empty());
            assert!(
                loaded
                    .notice
                    .is_some_and(|notice| notice.contains("left as it is"))
            );
        }
    }
}
