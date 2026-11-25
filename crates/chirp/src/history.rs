//! The history of what was sent: the requests as they were written, which variables they named
//! and not what these were worth, and how each answer went.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::Request;

/// How many requests the history keeps.
pub const LIMIT: usize = 200;

/// A request that was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// When it was sent, in seconds since the Unix epoch.
    pub at: i64,
    /// The request, as it was before its variables were filled in.
    pub request: Request,
    /// The environment it was sent in.
    #[serde(default)]
    pub environment: Option<String>,
    /// The status of the answer; none when there was no answer.
    #[serde(default)]
    pub status: Option<u16>,
    /// How long the answer took, in milliseconds.
    #[serde(default)]
    pub elapsed_ms: u64,
    /// How many bytes its body had.
    #[serde(default)]
    pub size: u64,
    /// What went wrong when there was no answer.
    #[serde(default)]
    pub error: Option<String>,
}

/// The requests sent, the newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    items: Vec<Item>,
}

impl History {
    /// The items, the newest first.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Adds `item` as the newest. The same request sent again moves up rather than repeating,
    /// and what is past [`LIMIT`] is dropped.
    pub fn push(&mut self, item: Item) {
        self.items
            .retain(|old| old.request != item.request || old.environment != item.environment);
        self.items.insert(0, item);
        self.items.truncate(LIMIT);
    }

    /// Forgets the item at `index`.
    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
        }
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Reads the history kept at `path`; an empty one when there is none or it cannot be read.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the history to `path`, through a temporary file so a crash keeps the old one.
    ///
    /// # Errors
    /// When the file cannot be written.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("json.tmp");
        std::fs::write(
            &temporary,
            serde_json::to_vec(self).map_err(io::Error::other)?,
        )?;
        std::fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(url: &str, at: i64) -> Item {
        Item {
            at,
            request: Request::get(url),
            environment: None,
            status: Some(200),
            elapsed_ms: 12,
            size: 34,
            error: None,
        }
    }

    #[test]
    fn the_newest_is_first_and_a_repeat_moves_up() {
        let mut history = History::default();
        history.push(item("http://a", 1));
        history.push(item("http://b", 2));
        history.push(item("http://a", 3));
        let urls: Vec<_> = history
            .items()
            .iter()
            .map(|i| i.request.url.as_str())
            .collect();
        assert_eq!(urls, ["http://a", "http://b"]);
        assert_eq!(history.items()[0].at, 3);
    }

    #[test]
    fn the_history_is_bounded() {
        let mut history = History::default();
        for number in 0..LIMIT + 20 {
            history.push(item(&format!("http://x/{number}"), 0));
        }
        assert_eq!(history.items().len(), LIMIT);
        assert_eq!(
            history.items()[0].request.url,
            format!("http://x/{}", LIMIT + 19)
        );
    }

    #[test]
    fn it_survives_a_save_and_a_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep").join("history.json");
        let mut history = History::default();
        history.push(item("http://a", 1));
        history.save(&path).unwrap();
        assert_eq!(History::load(&path), history);
        assert_eq!(
            History::load(&dir.path().join("none.json")),
            History::default()
        );
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(History::load(&path), History::default());
    }

    #[test]
    fn items_can_be_removed_and_cleared() {
        let mut history = History::default();
        history.push(item("http://a", 1));
        history.push(item("http://b", 2));
        history.remove(0);
        assert_eq!(history.items().len(), 1);
        history.remove(9);
        history.clear();
        assert_eq!(history.items(), []);
    }
}
