//! The saved connections of the user, kept in `connections.json` in the
//! configuration folder and shared by every window.
//!
//! The list is read once, when first needed, and every change is written at
//! once, off the interface thread, so a window that closes or crashes a moment
//! later has lost nothing. A file that cannot be understood is never written
//! over: the list stays empty for the run and says why, so that what is in the
//! file can still be mended or moved by hand.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use vireo_remote::{Connections, KeyringStore, LoadError, Vault};
use vireo_ui::gpui::{App, Context, Global, Subscription};

use crate::persist;

const FILE: &str = "connections.json";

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
    match Connections::parse(&text) {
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
            tracing::warn!(path = %path.display(), "ignoring the saved connections: {error}");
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
            connections
                .to_json()
                .map(String::into_bytes)
                .map_err(io::Error::other)
        });
    }
    Some(result)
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
