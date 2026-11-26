//! Colors for a text too large to parse as a whole.
//!
//! A tree takes about forty times the text it stands for, which is why
//! [`Syntax::parse`] gives none for a text over [`MAX_PARSE_BYTES`](crate::MAX_PARSE_BYTES).
//! What is on screen is a few kilobytes, though, so a [`Window`] parses
//! only a stretch around it, as if it were a file of its own. Its tree is
//! the size of that stretch, and it is read as it stands for as long as the
//! text it was cut from does not change.
//!
//! The colors are those of a file that starts and ends where the stretch
//! does: a string or a comment that opened before it colors its first lines
//! as code, until the end of its own, and the stretch is cut at a line
//! break whenever one is near enough, which makes that rare in source.

use std::{
    ops::Range,
    sync::{Arc, atomic::AtomicBool},
};

use ropey::Rope;

use crate::{HighlightSpan, Language, Syntax};

/// How far around the bytes asked for the stretch goes, on each side.
const MARGIN: usize = 8 * 1024;

/// The most a stretch holds, however much is asked for at once: a tree of it
/// takes about 10 MB and a fraction of a frame to make.
const MAX_BYTES: usize = 256 * 1024;

/// A stretch of a large text, parsed on its own.
#[derive(Clone)]
pub struct Window {
    syntax: Syntax,
    /// The text of the stretch.
    text: Rope,
    /// Where the stretch starts in the whole text, in bytes.
    start: usize,
    /// Whether the cap left out the end of what was asked for.
    capped: bool,
}

impl Window {
    /// Parses the stretch of `rope` around `wanted`, a range of bytes. `None` when
    /// the language has no grammar that parses it.
    pub fn around(language: Arc<Language>, rope: &Rope, wanted: &Range<usize>) -> Option<Self> {
        Self::around_by(language, rope, wanted, MARGIN)
    }

    fn around_by(
        language: Arc<Language>,
        rope: &Rope,
        wanted: &Range<usize>,
        margin: usize,
    ) -> Option<Self> {
        let bounds = bounds(rope, wanted, margin);
        let text = Rope::from(rope.byte_slice(bounds.clone()));
        let syntax = Syntax::parse(language, &text, None, &AtomicBool::new(false))?;
        Some(Self {
            syntax,
            text,
            start: bounds.start,
            capped: bounds.end < wanted.end.min(rope.len_bytes()),
        })
    }

    /// Whether the stretch holds `range`, which is then colored from it: all of it, or as
    /// much as a stretch can when the range is longer than that.
    pub fn covers(&self, range: &Range<usize>) -> bool {
        let end = self.start + self.text.len_bytes();
        self.start <= range.start && (range.end <= end || (self.capped && range.start < end))
    }

    /// Highlight spans inside `range` of the whole text, sorted by start and not
    /// overlapping, for the part of it the stretch holds.
    pub fn highlights(&self, range: &Range<usize>) -> Vec<HighlightSpan> {
        let end = range
            .end
            .min(self.start + self.text.len_bytes())
            .max(self.start);
        let start = range.start.max(self.start).min(end);
        let mut spans = self
            .syntax
            .highlights(&self.text, start - self.start..end - self.start);
        for span in &mut spans {
            span.range = span.range.start + self.start..span.range.end + self.start;
        }
        spans
    }
}

/// The bytes of `rope` to parse for `wanted`: it with `margin` on each side, cut at a
/// line break when one is within `margin` of the cut, and at most [`MAX_BYTES`].
fn bounds(rope: &Rope, wanted: &Range<usize>, margin: usize) -> Range<usize> {
    let len = rope.len_bytes();
    let from = wanted.start.min(len).saturating_sub(margin);
    let to = wanted.end.min(len).saturating_add(margin).min(len);
    let start = cut(rope, from, margin, false);
    let end = cut(rope, to, margin, true);
    // The cap leaves out the end of what is asked for, not its start.
    start..character_at(rope, end.min(start + MAX_BYTES))
}

/// The start of the character that has the byte `at`.
fn character_at(rope: &Rope, at: usize) -> usize {
    rope.char_to_byte(rope.byte_to_char(at))
}

/// The cut next to `at`, going `forward` or back: a line break when one is within `margin`
/// of it, else the start of the character it is in.
fn cut(rope: &Rope, at: usize, margin: usize, forward: bool) -> usize {
    let at = character_at(rope, at);
    let line = rope.byte_to_line(at);
    let (before, after) = (rope.line_to_byte(line), rope.line_to_byte(line + 1));
    if forward {
        if at == after || at == before {
            at
        } else if after - at <= margin {
            after
        } else {
            at
        }
    } else if at - before <= margin {
        before
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use crate::{LanguageRegistry, MAX_PARSE_BYTES};

    use super::*;

    fn rust() -> Arc<Language> {
        LanguageRegistry::new()
            .by_name("rust")
            .expect("bundled language")
    }

    fn item(number: usize) -> String {
        let mut text = String::new();
        writeln!(
            text,
            "/// Item {number}.\npub fn item_{number}(value: u32) -> String {{\n    let text = \"one {number}\";\n    format!(\"{{text}} {{}}\", value + {number}) // two\n}}\n"
        )
        .expect("writes to a string");
        text
    }

    fn doc(items: usize) -> Rope {
        Rope::from_str(&(0..items).map(item).collect::<String>())
    }

    #[test]
    fn a_stretch_colors_what_a_parse_of_the_whole_text_does() {
        let rope = doc(2_000);
        let whole = Syntax::parse(rust(), &rope, None, &AtomicBool::new(false)).expect("parses");
        let middle = rope.len_bytes() / 2;
        let wanted = middle..middle + 4_000;

        let window = Window::around_by(rust(), &rope, &wanted, 2_000).expect("parses");

        assert!(window.covers(&wanted));
        assert!(window.text.len_bytes() < rope.len_bytes() / 4);
        assert_eq!(
            window.highlights(&wanted),
            whole.highlights(&rope, wanted.clone())
        );
    }

    #[test]
    fn a_text_over_the_limit_is_colored_where_it_is_looked_at() {
        let rope = doc(MAX_PARSE_BYTES / 100);
        assert!(rope.len_bytes() > MAX_PARSE_BYTES);
        assert!(Syntax::parse(rust(), &rope, None, &AtomicBool::new(false)).is_none());
        let at = rope.len_bytes() - 10_000;
        let wanted = at..at + 3_000;

        let window = Window::around(rust(), &rope, &wanted).expect("parses");
        let spans = window.highlights(&wanted);

        assert!(window.text.len_bytes() <= MAX_BYTES);
        assert!(spans.len() > 100);
        assert!(
            spans
                .iter()
                .all(|span| wanted.start <= span.range.start && span.range.end <= wanted.end)
        );
        let keyword = spans
            .iter()
            .find(|span| rope.byte_slice(span.range.clone()) == "pub")
            .expect("a keyword is found");
        assert_eq!(keyword.highlight, crate::Highlight::Keyword);
    }

    #[test]
    fn the_stretch_starts_at_a_line_and_holds_what_was_asked_for() {
        let rope = doc(4_000);
        let wanted = 100_000..110_000;

        let bounds = bounds(&rope, &wanted, 5_000);

        assert_eq!(
            rope.line_to_byte(rope.byte_to_line(bounds.start)),
            bounds.start
        );
        assert!(bounds.start <= 95_000 && 115_000 <= bounds.end);
        // Asking for more than the cap is served from the start.
        let all = super::bounds(&rope, &(0..rope.len_bytes()), 5_000);
        assert_eq!(all.len(), MAX_BYTES);
    }

    #[test]
    fn one_line_without_end_is_cut_at_characters() {
        let rope = Rope::from_str(&format!("{}\n", "é = 1; ".repeat(200_000)));
        let wanted = 600_000..601_000;

        let bounds = bounds(&rope, &wanted, 4_000);

        assert!(bounds.len() < 10_000, "{bounds:?}");
        assert!(rope.byte_slice(bounds).len_bytes() > 0);
    }

    #[test]
    fn a_range_outside_the_stretch_is_not_covered() {
        let rope = doc(2_000);
        let window = Window::around_by(rust(), &rope, &(50_000..51_000), 2_000).expect("parses");

        assert!(!window.covers(&(0..1_000)));
        assert!(window.covers(&(50_000..51_000)));
        assert_eq!(window.highlights(&(0..1_000)), []);
    }
}
