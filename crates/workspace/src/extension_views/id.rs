//! The id of a view an extension contributes, as a small value that can be copied.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Every id that was ever asked for. An extension has a handful of views, so the few strings
/// kept for the life of the process cost nothing; what they buy is an id that is `Copy`, which
/// the views of the sidebar are passed around as.
static KNOWN: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

/// The id of a view, such as `acme.notes.main`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ViewId(&'static str);

impl ViewId {
    /// The id spelled `id`.
    pub(crate) fn new(id: &str) -> Self {
        let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
        let known = known.get_or_insert_with(HashSet::new);
        if let Some(found) = known.get(id) {
            return Self(found);
        }
        let leaked: &'static str = Box::leak(id.to_owned().into_boxed_str());
        known.insert(leaked);
        Self(leaked)
    }

    pub(crate) fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Debug for ViewId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ViewId({})", self.0)
    }
}

impl Serialize for ViewId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for ViewId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Ok(Self::new(&id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_text_is_the_same_id() {
        let a = ViewId::new("acme.notes.main");
        let b = ViewId::new(&String::from("acme.notes.main"));
        assert_eq!(a, b);
        assert!(std::ptr::eq(a.as_str(), b.as_str()));
        assert_ne!(a, ViewId::new("acme.notes.other"));
    }

    #[test]
    fn an_id_is_saved_as_its_text() {
        let id = ViewId::new("acme.notes.main");
        let json = serde_json::to_string(&id).expect("serializes");
        assert_eq!(json, r#""acme.notes.main""#);
        assert_eq!(serde_json::from_str::<ViewId>(&json).expect("parses"), id);
    }
}
