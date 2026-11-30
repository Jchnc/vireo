//! The notices that are shown once and have a "Don't Show Again": which of
//! them were turned off. It is kept with the rest of what Vireo remembers, so
//! a notice that was turned off stays off in every window and in every run.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// The most notices that are kept turned off, so a file that was edited by
/// hand cannot make the state grow without end.
const MAX_HINTS: usize = 256;

/// The notices the user turned off, by the name each one is known by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Hints {
    dismissed: BTreeSet<String>,
}

impl Hints {
    /// Whether nothing was turned off.
    pub(crate) fn is_empty(&self) -> bool {
        self.dismissed.is_empty()
    }

    /// Whether the notice `name` was turned off.
    pub(crate) fn is_dismissed(&self, name: &str) -> bool {
        self.dismissed.contains(name)
    }

    /// Turns the notice `name` off; whether that changed anything.
    pub(crate) fn dismiss(&mut self, name: &str) -> bool {
        self.dismissed.len() < MAX_HINTS && self.dismissed.insert(name.to_owned())
    }

    /// Turns every notice back on; how many were off.
    pub(crate) fn reset(&mut self) -> usize {
        let count = self.dismissed.len();
        self.dismissed.clear();
        count
    }

    /// Drops what a file kept beyond the most that are kept.
    pub(crate) fn truncate(&mut self) {
        while self.dismissed.len() > MAX_HINTS {
            self.dismissed.pop_last();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_stays_off_once_it_was_turned_off() {
        let mut hints = Hints::default();
        assert!(!hints.is_dismissed("luau-lsp"));
        assert!(hints.dismiss("luau-lsp"));
        assert!(hints.is_dismissed("luau-lsp"));
        assert!(
            !hints.dismiss("luau-lsp"),
            "turning it off twice changes nothing"
        );
        assert!(!hints.is_dismissed("other"));
    }

    #[test]
    fn resetting_brings_every_notice_back_and_counts_them() {
        let mut hints = Hints::default();
        hints.dismiss("a");
        hints.dismiss("b");
        assert_eq!(hints.reset(), 2);
        assert!(hints.is_empty());
        assert_eq!(hints.reset(), 0);
    }

    #[test]
    fn the_notices_kept_off_are_bounded() {
        let mut hints = Hints::default();
        for n in 0..MAX_HINTS + 10 {
            hints.dismiss(&format!("hint-{n}"));
        }
        assert_eq!(hints.dismissed.len(), MAX_HINTS);
        hints.dismissed.insert("zzz".to_owned());
        hints.truncate();
        assert_eq!(hints.dismissed.len(), MAX_HINTS);
    }
}
