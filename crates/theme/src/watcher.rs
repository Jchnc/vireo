use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::error::ThemeError;

const DEBOUNCE: Duration = Duration::from_millis(100);

/// Watches a directory and reports changed `*.toml` files.
///
/// Dropping the watcher stops it.
pub struct ThemeWatcher {
    _watcher: RecommendedWatcher,
}

impl ThemeWatcher {
    /// Starts watching `dir`.
    ///
    /// `on_change` runs on a background thread with the paths touched in a
    /// burst of events, coalesced over 100 ms.
    pub fn new(
        dir: &Path,
        mut on_change: impl FnMut(Vec<PathBuf>) + Send + 'static,
    ) -> Result<Self, ThemeError> {
        let (tx, rx) = mpsc::channel::<Event>();
        let mut watcher =
            notify::recommended_watcher(move |result: notify::Result<Event>| match result {
                Ok(event) => {
                    let _ = tx.send(event);
                }
                Err(err) => tracing::warn!(%err, "theme watcher error"),
            })?;
        watcher.watch(dir, RecursiveMode::NonRecursive)?;

        // Ends when the watcher is dropped and the sender with it.
        thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut changed = BTreeSet::new();
                collect_toml_paths(first, &mut changed);
                while let Ok(event) = rx.recv_timeout(DEBOUNCE) {
                    collect_toml_paths(event, &mut changed);
                }
                if !changed.is_empty() {
                    on_change(changed.into_iter().collect());
                }
            }
        });

        Ok(Self { _watcher: watcher })
    }
}

fn collect_toml_paths(event: Event, into: &mut BTreeSet<PathBuf>) {
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    into.extend(
        event
            .paths
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "toml")),
    );
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use tempfile::TempDir;

    use super::*;

    #[test]
    fn reports_written_toml_files_only() {
        let dir = TempDir::new().expect("temp dir");
        let (tx, rx) = mpsc::channel();
        let _watcher = ThemeWatcher::new(dir.path(), move |paths| {
            let _ = tx.send(paths);
        })
        .expect("watcher starts");

        fs::write(dir.path().join("ignored.txt"), "x").expect("writable");
        fs::write(dir.path().join("t.toml"), "name = \"T\"\n").expect("writable");

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let paths = rx.recv_timeout(left).expect("watcher fires within 5 s");
            assert!(
                paths
                    .iter()
                    .all(|p| p.extension().is_some_and(|e| e == "toml"))
            );
            if paths.iter().any(|p| p.ends_with("t.toml")) {
                break;
            }
        }
    }
}
