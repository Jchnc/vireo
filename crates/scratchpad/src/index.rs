//! What a scope keeps about its items besides the items: whether they are pinned and their tags.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::item::ItemRef;

/// What is known of one item besides its file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    /// Listed above the rest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// Words the item is found by, lowercase and without a leading `#`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

impl Meta {
    fn is_empty(&self) -> bool {
        !self.pinned && self.tags.is_empty()
    }
}

/// The `index.json` of one scope.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    #[serde(default)]
    items: BTreeMap<String, Meta>,
}

impl Index {
    /// What is known of `item`.
    pub fn get(&self, item: &ItemRef) -> Meta {
        self.items.get(&item.key()).cloned().unwrap_or_default()
    }

    /// Changes what is known of `item` with `change`. An item left with nothing to remember is
    /// dropped from the index, so the file does not grow with every item ever pinned.
    pub fn update(&mut self, item: &ItemRef, change: impl FnOnce(&mut Meta)) {
        let key = item.key();
        let mut meta = self.items.remove(&key).unwrap_or_default();
        change(&mut meta);
        meta.tags = clean_tags(std::mem::take(&mut meta.tags));
        if !meta.is_empty() {
            self.items.insert(key, meta);
        }
    }

    /// Moves what is known of `from` to `to`, for an item that was moved.
    pub fn rekey(&mut self, from: &ItemRef, to: &ItemRef) {
        if let Some(meta) = self.items.remove(&from.key()) {
            self.items.insert(to.key(), meta);
        }
    }

    /// Forgets `item`.
    pub fn forget(&mut self, item: &ItemRef) {
        self.items.remove(&item.key());
    }

    /// The text of the file.
    pub fn to_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(std::io::Error::from)
    }
}

/// Tags as they are kept: lowercase, trimmed, without a `#`, each once, in the order given.
pub(crate) fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = Vec::<String>::new();
    for tag in tags {
        let tag = tag.trim().trim_start_matches('#').trim().to_lowercase();
        if !tag.is_empty() && !tag.contains(char::is_whitespace) && !seen.contains(&tag) {
            seen.push(tag);
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::{Kind, Scope};

    fn note(file: &str) -> ItemRef {
        ItemRef {
            scope: Scope::Global,
            kind: Kind::Note,
            file: file.to_owned(),
        }
    }

    #[test]
    fn tags_are_cleaned_when_they_are_set() {
        let mut index = Index::default();
        index.update(&note("a.md"), |meta| {
            meta.tags = vec![
                "#Rust".into(),
                " rust ".into(),
                "two words".into(),
                String::new(),
            ];
        });
        assert_eq!(index.get(&note("a.md")).tags, ["rust"]);
    }

    #[test]
    fn an_item_with_nothing_to_remember_leaves_no_trace() {
        let mut index = Index::default();
        index.update(&note("a.md"), |meta| meta.pinned = true);
        assert!(index.get(&note("a.md")).pinned);
        index.update(&note("a.md"), |meta| meta.pinned = false);
        assert_eq!(index, Index::default());
    }

    #[test]
    fn what_is_known_follows_a_moved_item() {
        let mut index = Index::default();
        index.update(&note("a.md"), |meta| meta.pinned = true);
        index.rekey(&note("a.md"), &note("b.md"));
        assert!(index.get(&note("b.md")).pinned);
        assert!(!index.get(&note("a.md")).pinned);
    }

    #[test]
    fn the_index_round_trips_through_json() {
        let mut index = Index::default();
        index.update(&note("a.md"), |meta| {
            meta.pinned = true;
            meta.tags = vec!["x".into()];
        });
        let bytes = index.to_bytes().expect("serializes");
        let back: Index = serde_json::from_slice(&bytes).expect("parses");
        assert_eq!(back, index);
    }
}
