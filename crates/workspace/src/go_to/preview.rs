//! Previewing a hit in the editor behind the picker: which hits have a place
//! to show, and what puts the editor back as it was.

use super::list::Target;

/// A place of the file being edited that a hit leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// A byte offset of the text.
    Offset(usize),
    /// A line, 0-based.
    Line(usize),
}

impl Place {
    /// The place `target` leads to in the file being edited, if it leads
    /// there at all.
    pub(crate) fn of(target: &Target) -> Option<Self> {
        match target {
            Target::Symbol(offset) => Some(Self::Offset(*offset)),
            Target::Line(jump) => Some(Self::Line(jump.line)),
            _ => None,
        }
    }

    /// The line to show, kept within a text of `line_count` lines. `row_of`
    /// tells the line a byte offset is on.
    pub(crate) fn line(self, row_of: impl FnOnce(usize) -> usize, line_count: usize) -> usize {
        let line = match self {
            Self::Offset(offset) => row_of(offset),
            Self::Line(line) => line,
        };
        line.min(line_count.saturating_sub(1))
    }
}

/// What a preview does to one editor, and what it takes to leave it as it
/// was found: `S` is where the editor was looking before.
#[derive(Debug)]
pub(crate) struct Session<S> {
    before: S,
    /// Whether the editor shows something else than `before` now.
    displaced: bool,
}

impl<S> Session<S> {
    /// A session over an editor that was looking at `before`.
    pub(crate) fn new(before: S) -> Self {
        Self {
            before,
            displaced: false,
        }
    }

    /// Notes that the editor was made to show something.
    pub(crate) fn displace(&mut self) {
        self.displaced = true;
    }

    /// Where the editor must look again for it to be as it was, when it is
    /// not now; afterwards it is.
    pub(crate) fn back(&mut self) -> Option<&S> {
        std::mem::take(&mut self.displaced).then_some(&self.before)
    }

    /// Ends the session. Where the editor was looking is given back unless
    /// `keep`, which leaves it showing what it shows.
    pub(crate) fn end(self, keep: bool) -> Option<S> {
        (self.displaced && !keep).then_some(self.before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::go_to::query::Jump;

    #[test]
    fn symbols_and_lines_have_a_place_and_other_hits_none() {
        assert_eq!(Place::of(&Target::Symbol(40)), Some(Place::Offset(40)));
        let jump = Jump { line: 9, column: 2 };
        assert_eq!(Place::of(&Target::Line(jump)), Some(Place::Line(9)));
        assert_eq!(Place::of(&Target::Fill("@".into())), None);
        assert_eq!(
            Place::of(&Target::File {
                path: "a.rs".into(),
                jump: Some(jump),
            }),
            None
        );
    }

    #[test]
    fn the_line_of_a_place_stays_inside_the_text() {
        let row_of = |offset: usize| offset / 10;
        assert_eq!(Place::Offset(35).line(row_of, 100), 3);
        assert_eq!(Place::Offset(5_000).line(row_of, 100), 99);
        assert_eq!(Place::Line(7).line(row_of, 100), 7);
        assert_eq!(Place::Line(700).line(row_of, 100), 99);
        assert_eq!(Place::Line(3).line(row_of, 0), 0);
    }

    #[test]
    fn an_editor_nothing_was_shown_in_has_nothing_to_put_back() {
        let mut session = Session::new("top");
        assert_eq!(session.back(), None);
        assert_eq!(session.end(false), None);
    }

    #[test]
    fn leaving_a_shown_place_puts_the_editor_back_once() {
        let mut session = Session::new("top");
        session.displace();
        assert_eq!(session.back(), Some(&"top"));
        // Already back: nothing more to do until something is shown again.
        assert_eq!(session.back(), None);
        assert_eq!(session.end(false), None);
        let mut session = Session::new("top");
        session.displace();
        assert_eq!(session.back(), Some(&"top"));
        session.displace();
        assert_eq!(session.end(false), Some("top"));
    }

    #[test]
    fn dismissing_restores_and_choosing_keeps_the_place() {
        let mut dismissed = Session::new((12.5, "cursor"));
        dismissed.displace();
        assert_eq!(dismissed.end(false), Some((12.5, "cursor")));
        let mut chosen = Session::new((12.5, "cursor"));
        chosen.displace();
        assert_eq!(chosen.end(true), None);
    }
}
