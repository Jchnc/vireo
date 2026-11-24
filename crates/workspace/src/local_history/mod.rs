//! A safety net that works without git: the copies of a file kept before a
//! save, a reload from disk, a discard of changes or a restore replaces its
//! text.
//!
//! [`store`] keeps the copies in the configuration folder, one folder per
//! file. Everything that touches the disk runs on the writer thread of
//! [`persist`](crate::persist), behind the writes asked for before it, so
//! typing and saving never wait for a copy to be stored. Reading the list
//! back is for the caller to do off the UI thread.

mod age;
mod hash;
mod index;
mod store;

use std::path::{Path, PathBuf};
use std::sync::Once;
use std::time::{SystemTime, UNIX_EPOCH};

use vireo_fs::{FileKind, Fs};
use vireo_git::{Repository, RowKind, aligned_rows};

pub(crate) use age::{ago, now_seconds};
pub(crate) use index::{Entry, Reason};
pub(crate) use store::{Limits, Store};

use crate::persist;
use crate::settings::LocalHistorySettings;

/// The limits the settings ask for, or `None` while history is turned off.
pub(crate) fn limits(settings: &LocalHistorySettings) -> Option<Limits> {
    const DAY_SECONDS: u64 = 24 * 60 * 60;
    settings.enabled.then(|| Limits {
        copies: settings.max_entries.max(1),
        bytes: (settings.max_file_size_kb as u64).saturating_mul(1024),
        age: (settings.max_age_days as u64).saturating_mul(DAY_SECONDS),
    })
}

/// Seconds since the Unix epoch.
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The folder of every file's copies, in the configuration folder.
pub(crate) fn store() -> Option<Store> {
    vireo_platform::config_dir().map(|dir| Store::new(dir.join("history")))
}

/// How a file is named in the store: where it lives, as text.
pub(crate) fn path_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether a file of `len` bytes is small enough to keep a copy of.
pub(crate) fn fits(len: u64, limits: &Limits) -> bool {
    len <= limits.bytes
}

/// Keeps what `content` returns, the file at `path` as it is encoded, as a
/// copy. Returns at once: `content` runs and the copy is stored in the
/// background, so it may do the work of encoding a text taken with
/// [`Editor::encoder`](vireo_editor_core::Editor::encoder).
pub(crate) fn keep(
    path: &Path,
    content: impl FnOnce() -> Vec<u8> + Send + 'static,
    reason: Reason,
    limits: Limits,
) {
    let Some(store) = store() else {
        return;
    };
    let key = path_key(path);
    prune_once(&store, limits);
    persist::run(move || {
        if let Err(err) = store.snapshot(&key, &content(), reason, now(), &limits) {
            tracing::warn!(path = key, "cannot keep a copy of the file: {err}");
        }
    });
}

/// A copy of a file's text taken now, to keep once it is known to matter:
/// taking it costs nothing, however big the file is.
pub(crate) struct Taken {
    path: PathBuf,
    content: Box<dyn FnOnce() -> Vec<u8> + Send>,
    limits: Limits,
}

impl Taken {
    pub(crate) fn new(
        path: PathBuf,
        content: impl FnOnce() -> Vec<u8> + Send + 'static,
        limits: Limits,
    ) -> Self {
        Self {
            path,
            content: Box::new(content),
            limits,
        }
    }

    /// Keeps the copy, see [`keep`].
    pub(crate) fn keep(self, reason: Reason) {
        keep(&self.path, self.content, reason, self.limits);
    }
}

/// Keeps what the file at `path` holds on disk now as a copy, for a change
/// that is about to replace it. Files that are missing, too big or not
/// regular are left out.
///
/// The file is read here, not in the background, since the change must not
/// get ahead of the read; the size is checked first so a big file costs
/// nothing.
pub(crate) fn keep_file(path: &Path, reason: Reason, limits: Limits) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    if !metadata.is_file() || !fits(metadata.len(), &limits) {
        return;
    }
    match std::fs::read(path) {
        Ok(bytes) => keep(path, move || bytes, reason, limits),
        Err(err) => {
            tracing::debug!(path = %path.display(), "cannot read the file to keep it: {err}");
        }
    }
}

/// Like [`keep_file`] for a file on another machine, which `fs` reads. Meant for the save that is
/// about to replace it: the copy is read before the save is sent.
pub(crate) async fn keep_remote_file(fs: &dyn Fs, path: &Path, reason: Reason, limits: Limits) {
    if let Some(bytes) = read_to_keep(fs, path, &limits).await {
        keep(path, move || bytes, reason, limits);
    }
}

/// What the file at `path` holds, when it is a regular file small enough to keep. The size is
/// checked first so a big file is not read.
async fn read_to_keep(fs: &dyn Fs, path: &Path, limits: &Limits) -> Option<Vec<u8>> {
    let metadata = fs.metadata(path).await.ok()?;
    if metadata.kind != FileKind::File || !fits(metadata.len, limits) {
        return None;
    }
    fs.read(path)
        .await
        .inspect_err(|err| {
            tracing::debug!(path = %path.display(), "cannot read the file to keep it: {err}");
        })
        .ok()
}

/// Keeps what the files on disk hold that git sees as changed and that are
/// `paths`, or lie under them, for a discard about to replace them. Meant
/// for the thread that runs the discard.
pub(crate) fn keep_changed(repo: &Repository, paths: &[PathBuf], limits: Limits) {
    let changes = match repo.changes() {
        Ok(changes) => changes,
        Err(err) => {
            tracing::debug!("cannot list the files to keep before a discard: {err}");
            return;
        }
    };
    for change in &changes.unstaged {
        if paths.iter().any(|path| change.path.starts_with(path)) {
            keep_file(&change.path, Reason::Reverted, limits);
        }
    }
}

/// Applies the limits to every file's copies, once per run: old copies of
/// files that are no longer saved to would otherwise stay for good.
fn prune_once(store: &Store, limits: Limits) {
    static PRUNED: Once = Once::new();
    PRUNED.call_once(|| {
        let store = store.clone();
        persist::run(move || {
            if let Err(err) = store.prune(&limits, now()) {
                tracing::debug!("cannot prune the local history: {err}");
            }
        });
    });
}

/// The text of a copy, as the editor reads a file: line breaks turned into
/// `\n`, and a byte order mark left out. `None` when it is not text.
pub(crate) fn text_of(bytes: &[u8], path: &Path) -> Option<String> {
    vireo_editor_core::decode(bytes, path)
        .ok()
        .map(|loaded| loaded.rope.to_string())
}

/// The lines `current` has that `base` does not, and the lines of `base`
/// that `current` lacks, counted as the comparison view counts them.
pub(crate) fn line_changes(base: &str, current: &str) -> (usize, usize) {
    if base == current {
        return (0, 0);
    }
    let rows = aligned_rows(base, current);
    let count = |kinds: [RowKind; 2]| rows.iter().filter(|row| kinds.contains(&row.kind)).count();
    (
        count([RowKind::Added, RowKind::Changed]),
        count([RowKind::Removed, RowKind::Changed]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_follow_the_settings_and_vanish_when_turned_off() {
        let settings = LocalHistorySettings {
            enabled: true,
            max_entries: 7,
            max_file_size_kb: 2,
            max_age_days: 3,
        };
        assert_eq!(
            limits(&settings),
            Some(Limits {
                copies: 7,
                bytes: 2048,
                age: 3 * 86_400,
            })
        );
        let off = LocalHistorySettings {
            enabled: false,
            ..settings
        };
        assert_eq!(limits(&off), None);
    }

    #[test]
    fn the_default_settings_give_the_default_limits() {
        assert_eq!(
            limits(&LocalHistorySettings::default()),
            Some(Limits::default())
        );
    }

    #[test]
    fn a_count_of_zero_still_keeps_a_copy() {
        let settings = LocalHistorySettings {
            max_entries: 0,
            ..LocalHistorySettings::default()
        };
        assert_eq!(limits(&settings).map(|limits| limits.copies), Some(1));
    }

    #[test]
    fn the_size_limit_includes_its_edge() {
        let limits = Limits {
            bytes: 10,
            ..Limits::default()
        };
        assert!(fits(10, &limits));
        assert!(!fits(11, &limits));
    }

    #[test]
    fn lines_are_counted_against_the_current_text() {
        assert_eq!(line_changes("a\nb\n", "a\nb\n"), (0, 0));
        assert_eq!(line_changes("a\nb\n", "a\nb\nc\nd\n"), (2, 0));
        assert_eq!(line_changes("a\nb\nc\n", "a\n"), (0, 2));
        // A line edited in place is one added and one removed.
        assert_eq!(line_changes("a\nb\n", "a\nB\n"), (1, 1));
    }

    #[test]
    fn files_of_two_hosts_with_the_same_path_have_their_own_copies() {
        let on = |host: &str| path_key(&vireo_remote::root_for(host).join("home").join("a.rs"));
        assert_ne!(on("box"), on("other"));
        assert!(on("box").contains("box"));
        assert_ne!(on("box"), path_key(Path::new("a.rs")));
    }

    #[test]
    fn a_file_is_read_to_be_kept_only_when_it_is_a_small_regular_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let small = dir.path().join("small.txt");
        std::fs::write(&small, "kept").expect("write");
        let big = dir.path().join("big.txt");
        std::fs::write(&big, vec![b'x'; 100]).expect("write");
        let limits = Limits {
            bytes: 10,
            ..Limits::default()
        };
        let fs = vireo_fs::local();
        let read = |path: &Path| futures::executor::block_on(read_to_keep(&*fs, path, &limits));
        assert_eq!(read(&small), Some(b"kept".to_vec()));
        assert_eq!(read(&big), None);
        assert_eq!(read(dir.path()), None);
        assert_eq!(read(&dir.path().join("missing")), None);
    }

    #[test]
    fn a_copy_reads_as_the_editor_would_read_the_file() {
        let path = Path::new("a.txt");
        assert_eq!(
            text_of(b"\xef\xbb\xbfone\r\ntwo\r\n", path).as_deref(),
            Some("one\ntwo\n")
        );
        assert_eq!(text_of(&[0xff, 0xfe, 0x00], path), None);
    }
}
