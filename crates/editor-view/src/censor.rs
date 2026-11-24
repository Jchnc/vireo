//! Hiding the values of a dotenv file while it is read.
//!
//! The hiding is only in how lines are drawn: the buffer keeps the real text,
//! so copying, searching and saving see it. A value shows while a cursor is
//! in it, which is what lets it be edited, and hides again when the cursor
//! leaves. Of a value over several lines, such as a private key, only the
//! lines a cursor is in show.

use std::borrow::Cow;
use std::ops::Range;

use vireo_editor_core::{Buffer, Selections};
use vireo_language::{Secret, secrets};

/// The values of the document that are hidden, and which of them show.
#[derive(Default)]
pub(crate) struct Censor {
    /// Whether values are to be hidden at all, which is a setting.
    enabled: bool,
    /// Whether the document is one that has values to hide.
    applies: bool,
    /// Buffer version `values` was found in.
    scanned: Option<u64>,
    /// The values, ordered by line.
    values: Vec<Secret>,
    /// Lines of the values a cursor is in, ordered.
    shown: Vec<usize>,
    /// Counts the changes in what is hidden, for what is drawn from it.
    generation: u64,
}

impl Censor {
    /// Hides values, or stops. Returns whether that changed anything.
    pub(crate) fn set_enabled(&mut self, enabled: bool) -> bool {
        let changed = self.enabled != enabled;
        self.enabled = enabled;
        changed
    }

    /// Whether the user asked for values to be hidden.
    pub(crate) fn enabled(&self) -> bool {
        self.enabled
    }

    /// Changes whenever the lines that draw differently change.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Brings what is hidden up to date with the text and the cursors.
    ///
    /// `applies` is whether the document is a dotenv file. Nothing is done
    /// while the text and the cursors are the same as the last time.
    pub(crate) fn sync(&mut self, applies: bool, buffer: &Buffer, selections: &Selections) {
        let applies = applies && self.enabled;
        let mut changed = applies != self.applies;
        self.applies = applies;
        if applies {
            if self.scanned != Some(buffer.version()) {
                let lines: Vec<Cow<str>> = buffer.rope().lines().map(Cow::from).collect();
                self.values = secrets(lines.iter().map(AsRef::as_ref));
                self.scanned = Some(buffer.version());
                changed = true;
            }
            let shown = self.shown_by(buffer, selections);
            if shown != self.shown {
                self.shown = shown;
                changed = true;
            }
        } else {
            self.scanned = None;
            changed |= !self.values.is_empty();
            self.values.clear();
            self.shown.clear();
        }
        if changed {
            self.generation += 1;
        }
    }

    /// Lines of the values that have a cursor in them or at their ends.
    fn shown_by(&self, buffer: &Buffer, selections: &Selections) -> Vec<usize> {
        let mut shown: Vec<usize> = selections
            .iter()
            .filter_map(|selection| {
                let at = buffer.offset_to_point(selection.head);
                let value = self.value_on(at.row)?;
                (value.columns.start <= at.column && at.column <= value.columns.end)
                    .then_some(value.line)
            })
            .collect();
        shown.sort_unstable();
        shown.dedup();
        shown
    }

    fn value_on(&self, line: usize) -> Option<&Secret> {
        let at = self.values.binary_search_by_key(&line, |v| v.line).ok()?;
        Some(&self.values[at])
    }

    /// The byte columns of `line` that are drawn as bullets, if any.
    pub(crate) fn hidden_on(&self, line: usize) -> Option<Range<usize>> {
        let value = self.value_on(line)?;
        self.shown
            .binary_search(&line)
            .is_err()
            .then(|| value.columns.clone())
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Selection;

    use super::*;

    const TEXT: &str = "A=one\nB=\"two\nthree\"\n# c\n";

    fn censored(text: &str, cursor: usize) -> (Censor, Buffer) {
        let buffer = Buffer::new(text);
        let mut censor = Censor::default();
        censor.set_enabled(true);
        let selections = Selections::single(Selection::cursor(cursor));
        censor.sync(true, &buffer, &selections);
        (censor, buffer)
    }

    #[test]
    fn values_are_hidden_where_no_cursor_is() {
        let (censor, _) = censored(TEXT, 0);
        assert_eq!(censor.hidden_on(0), Some(2..5));
        assert_eq!(censor.hidden_on(1), Some(3..6));
        assert_eq!(censor.hidden_on(2), Some(0..5));
        assert_eq!(censor.hidden_on(3), None);
    }

    #[test]
    fn a_cursor_in_a_value_shows_its_line_only() {
        // Inside "two", on the first line of a value over two lines.
        let (censor, _) = censored(TEXT, 10);
        assert_eq!(censor.hidden_on(0), Some(2..5));
        assert_eq!(censor.hidden_on(1), None);
        assert_eq!(censor.hidden_on(2), Some(0..5));
        // At the end of an unquoted value, where typing continues it.
        let (censor, _) = censored(TEXT, 5);
        assert_eq!(censor.hidden_on(0), None);
    }

    #[test]
    fn a_cursor_on_the_key_leaves_the_value_hidden() {
        let (censor, _) = censored(TEXT, 1);
        assert_eq!(censor.hidden_on(0), Some(2..5));
    }

    #[test]
    fn nothing_is_hidden_when_off_or_for_other_files() {
        let buffer = Buffer::new(TEXT);
        let selections = Selections::single(Selection::cursor(0));
        let mut censor = Censor::default();
        censor.sync(true, &buffer, &selections);
        assert_eq!(censor.hidden_on(0), None);
        censor.set_enabled(true);
        censor.sync(false, &buffer, &selections);
        assert_eq!(censor.hidden_on(0), None);
        censor.sync(true, &buffer, &selections);
        assert_eq!(censor.hidden_on(0), Some(2..5));
    }

    #[test]
    fn the_generation_moves_only_when_what_is_hidden_does() {
        let (mut censor, buffer) = censored(TEXT, 0);
        let first = censor.generation();
        let selections = Selections::single(Selection::cursor(0));
        censor.sync(true, &buffer, &selections);
        assert_eq!(censor.generation(), first);
        // Another place on the key changes nothing.
        let selections = Selections::single(Selection::cursor(1));
        censor.sync(true, &buffer, &selections);
        assert_eq!(censor.generation(), first);
        let selections = Selections::single(Selection::cursor(3));
        censor.sync(true, &buffer, &selections);
        assert_ne!(censor.generation(), first);
    }
}
