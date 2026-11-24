//! Keeping what the tools printed.

use std::path::PathBuf;
use std::time::Duration;

/// How long an entry is trusted: toolchains update, and their texts with them.
const MAX_AGE: Duration = Duration::from_hours(30 * 24);

/// Texts kept on disk, in a folder per kind of text.
#[derive(Debug, Clone, Default)]
pub struct Cache {
    dir: Option<PathBuf>,
}

impl Cache {
    /// A cache in `dir`, which is made when something is first kept. Without one nothing is
    /// kept.
    #[must_use]
    pub fn in_dir(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// The text kept for `key` of `scope`, unless it is gone or has grown old.
    #[must_use]
    pub fn get(&self, scope: &str, key: &str) -> Option<String> {
        self.get_within(scope, key, MAX_AGE)
    }

    fn get_within(&self, scope: &str, key: &str, max_age: Duration) -> Option<String> {
        let path = self.path(scope, key)?;
        let age = std::fs::metadata(&path).ok()?.modified().ok()?.elapsed();
        // A file from the future is as good as a new one.
        if age.is_ok_and(|age| age > max_age) {
            return None;
        }
        std::fs::read_to_string(path).ok()
    }

    /// Keeps `text` for `key` of `scope`. A failure only means the next ask runs the tool again.
    pub fn put(&self, scope: &str, key: &str, text: &str) {
        let Some(path) = self.path(scope, key) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, text);
    }

    fn path(&self, scope: &str, key: &str) -> Option<PathBuf> {
        Some(
            self.dir
                .as_ref()?
                .join(file_safe(scope))
                .join(format!("{}.md", file_safe(key))),
        )
    }
}

/// `name` with everything that could leave its folder or upset a file system replaced.
fn file_safe(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    #[test]
    fn a_kept_text_comes_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = Cache::in_dir(Some(dir.path().join("explain")));
        assert_eq!(cache.get("rustc", "E0425"), None);
        cache.put("rustc", "E0425", "An unresolved name.");
        assert_eq!(
            cache.get("rustc", "E0425").as_deref(),
            Some("An unresolved name.")
        );
        assert_eq!(cache.get("rustc", "E0426"), None);
    }

    #[test]
    fn nothing_is_kept_without_a_folder() {
        let cache = Cache::in_dir(None);
        cache.put("rustc", "E0425", "text");
        assert_eq!(cache.get("rustc", "E0425"), None);
    }

    #[test]
    fn old_texts_are_read_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = Cache::in_dir(Some(dir.path().to_path_buf()));
        cache.put("rustc", "E0425", "text");
        let file = dir.path().join("rustc").join("E0425.md");
        let old = SystemTime::now() - MAX_AGE - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .and_then(|file| file.set_modified(old))
            .expect("set the age");
        assert_eq!(cache.get("rustc", "E0425"), None);
        assert_eq!(
            cache.get_within("rustc", "E0425", MAX_AGE * 2).as_deref(),
            Some("text")
        );
    }

    #[test]
    fn keys_cannot_leave_their_folder() {
        assert_eq!(file_safe("../clippy::lint"), "___clippy__lint");
        let dir = tempfile::tempdir().expect("temp dir");
        let cache = Cache::in_dir(Some(dir.path().join("explain")));
        cache.put("clippy", "../../escape", "text");
        assert!(!dir.path().join("escape.md").exists());
        assert_eq!(cache.get("clippy", "../../escape").as_deref(), Some("text"));
    }
}
