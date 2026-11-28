//! The history of what was sent: the requests as they were written, which variables they named
//! and not what these were worth, and how each answer went.

use std::collections::BTreeSet;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::day;
use crate::model::Request;
use crate::secrets;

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

impl Item {
    /// Whether the item answers a search: each word of `query` is somewhere in its method, its
    /// address, its status or the environment it was sent in, whatever the case.
    pub fn matches(&self, query: &str) -> bool {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return true;
        }
        let text = format!(
            "{} {} {} {}",
            self.request.method,
            self.request.url,
            self.status
                .map(|status| status.to_string())
                .unwrap_or_default(),
            self.environment.as_deref().unwrap_or_default(),
        )
        .to_lowercase();
        words.iter().all(|word| text.contains(word))
    }
}

/// The items of one day of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What the day is called: `Today`, `Yesterday`, a weekday or a date.
    pub label: String,
    /// The positions of its items in [`History::items`], newest first.
    pub items: Vec<usize>,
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

    /// The items that answer `query`, as the days they were sent on, the newest day first. `now`
    /// is the moment it is, and `utc_offset` how far ahead of UTC the local time is, in seconds.
    pub fn groups(&self, query: &str, now: i64, utc_offset: i64) -> Vec<Group> {
        let today = day::day_of(now, utc_offset);
        let mut groups: Vec<(i64, Group)> = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            if !item.matches(query) {
                continue;
            }
            let on = day::day_of(item.at, utc_offset).min(today);
            match groups.last_mut() {
                Some((day, group)) if *day == on => group.items.push(index),
                _ => groups.push((
                    on,
                    Group {
                        label: day::label(on, today),
                        items: vec![index],
                    },
                )),
            }
        }
        groups.into_iter().map(|(_, group)| group).collect()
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

    /// A copy that holds no secret: each one the requests carry (see [`secrets`]) is given to
    /// `keep`, which keeps it somewhere and answers the id of the place, or `None` when it could
    /// not be kept, and a placeholder with that id stands in its place.
    #[must_use]
    pub fn concealed(&self, mut keep: impl FnMut(&str) -> Option<String>) -> Self {
        let mut copy = self.clone();
        for item in &mut copy.items {
            secrets::conceal(&mut item.request, &mut keep);
        }
        copy
    }

    /// Puts back the secrets whose placeholders the requests hold: `lookup` is given the id of
    /// each and answers the secret, or `None` when it is not to be found.
    pub fn reveal(&mut self, mut lookup: impl FnMut(&str) -> Option<String>) {
        for item in &mut self.items {
            secrets::reveal(&mut item.request, &mut lookup);
        }
    }

    /// The ids of the secrets the requests have placeholders for.
    pub fn secret_ids(&self) -> BTreeSet<String> {
        self.items
            .iter()
            .flat_map(|item| secrets::ids(&item.request))
            .collect()
    }

    /// Whether a request holds a secret as plain text.
    pub fn holds_secrets(&self) -> bool {
        self.items
            .iter()
            .any(|item| secrets::holds_secret(&item.request))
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
    fn a_concealed_history_keeps_no_secret_and_reveals_them_again() {
        let mut signed = item("https://ana:hunter2@api.test/x", 1);
        signed
            .request
            .headers
            .push(crate::Header::new("Authorization", "Bearer abc"));
        let mut history = History::default();
        history.push(item("http://plain/", 0));
        history.push(signed);
        assert!(history.holds_secrets());

        let mut kept = Vec::new();
        let concealed = history.concealed(|secret| {
            kept.push(secret.to_owned());
            Some(format!("id{}", kept.len()))
        });
        assert!(!concealed.holds_secrets());
        let written = serde_json::to_string(&concealed).unwrap();
        assert!(
            !written.contains("hunter2") && !written.contains("abc"),
            "{written}"
        );
        assert_eq!(
            concealed.secret_ids().into_iter().collect::<Vec<_>>(),
            ["id1", "id2"]
        );

        let mut back = concealed;
        back.reveal(|id| kept.get(id[2..].parse::<usize>().ok()? - 1).cloned());
        assert_eq!(back, history);
    }

    #[test]
    fn a_search_needs_every_word_to_be_found() {
        let mut one = item("http://api.test/users", 1);
        one.environment = Some("staging".to_owned());
        assert!(one.matches(""));
        assert!(one.matches("USERS get"));
        assert!(one.matches("200 staging"));
        assert!(!one.matches("users post"));
        assert!(!one.matches("prod"));
    }

    #[test]
    fn the_history_is_grouped_by_day_and_filtered() {
        const DAY: i64 = 86_400;
        let now = 100 * DAY + 3_600;
        let mut history = History::default();
        history.push(item("http://old/a", 90 * DAY));
        history.push(item("http://x/b", 99 * DAY + 5));
        history.push(item("http://x/c", 100 * DAY + 10));
        history.push(item("http://x/d", 100 * DAY + 20));
        let groups = history.groups("", now, 0);
        let shown: Vec<_> = groups
            .iter()
            .map(|group| (group.label.as_str(), group.items.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Today", vec![0, 1]),
                ("Yesterday", vec![2]),
                ("1 Apr", vec![3])
            ]
        );
        let found = history.groups("old", now, 0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].items, [3]);
        assert_eq!(history.groups("nothing like this", now, 0).len(), 0);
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
