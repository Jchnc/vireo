//! Brackets and quotes: what closes what, and finding a bracket's partner.

use std::ops::Range;

use ropey::Rope;

// Far enough for any real block, short enough that an unbalanced bracket in
// a huge file cannot stall the UI thread.
const SCAN_LIMIT: usize = 100_000;

/// How typing behaves in a language: which characters pair up, and after which
/// ones a new line is indented. The default is what most languages share.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typing {
    /// Pairs of brackets as `(opening, closing)`. Typing the opening one writes
    /// the closing one too, the cursor next to either shows its partner, and a
    /// new line after the opening one is indented. ASCII only.
    pub brackets: Vec<(char, char)>,
    /// Characters that close themselves when typed, such as `"`.
    pub quotes: Vec<char>,
    /// Characters other than the opening brackets after which a new line is
    /// indented, such as the `:` of Python.
    pub indent_after: Vec<char>,
    /// Characters that are part of a word besides letters, digits and `_`, so that moving by words
    /// and selecting a word take `requests-per-minute` whole.
    pub word_chars: Vec<char>,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            brackets: vec![('(', ')'), ('[', ']'), ('{', '}')],
            quotes: vec!['"', '\'', '`'],
            indent_after: vec![':'],
            word_chars: Vec::new(),
        }
    }
}

impl Typing {
    /// The closer typed for `open`, for brackets only.
    pub(crate) fn bracket_close(&self, open: char) -> Option<char> {
        self.brackets
            .iter()
            .find_map(|&(opening, closing)| (opening == open).then_some(closing))
    }

    pub(crate) fn is_closing_bracket(&self, c: char) -> bool {
        self.brackets.iter().any(|&(_, closing)| closing == c)
    }

    pub(crate) fn is_quote(&self, c: char) -> bool {
        self.quotes.contains(&c)
    }

    /// Whether a new line goes one level deeper after `c`.
    pub(crate) fn indents_after(&self, c: char) -> bool {
        self.bracket_close(c).is_some() || self.indent_after.contains(&c)
    }
}

pub(crate) fn char_after(rope: &Rope, offset: usize) -> Option<char> {
    rope.get_char(rope.byte_to_char(offset.min(rope.len_bytes())))
}

pub(crate) fn char_before(rope: &Rope, offset: usize) -> Option<char> {
    rope.byte_to_char(offset.min(rope.len_bytes()))
        .checked_sub(1)
        .map(|index| rope.char(index))
}

/// The bytes covering an empty pair such as `()` or `""` around `offset`.
pub(crate) fn empty_pair_around(
    typing: &Typing,
    rope: &Rope,
    offset: usize,
) -> Option<Range<usize>> {
    let before = char_before(rope, offset)?;
    let after = char_after(rope, offset)?;
    let pair =
        typing.bracket_close(before) == Some(after) || (typing.is_quote(before) && before == after);
    pair.then(|| offset - before.len_utf8()..offset + after.len_utf8())
}

/// The bracket next to `offset` and its partner, as byte offsets.
///
/// A bracket right before `offset` wins over one right after it; when the
/// preferred one has no partner the other is tried.
pub(crate) fn matching_bracket(
    typing: &Typing,
    rope: &Rope,
    offset: usize,
) -> Option<(usize, usize)> {
    let at = rope.byte_to_char(offset.min(rope.len_bytes()));
    let after = (at < rope.len_chars()).then_some(at);
    [at.checked_sub(1), after]
        .into_iter()
        .flatten()
        .find_map(|index| {
            let partner = partner_of(typing, rope, index)?;
            Some((rope.char_to_byte(index), rope.char_to_byte(partner)))
        })
}

/// Char index of the bracket matching the one at `index`.
///
/// Only brackets of the same kind are counted, so a stray `]` inside
/// parentheses does not hide the `)`.
fn partner_of(typing: &Typing, rope: &Rope, index: usize) -> Option<usize> {
    let found = rope.char(index);
    let (open, close, forward) = typing
        .brackets
        .iter()
        .find_map(|&(open, close)| match found {
            c if c == open => Some((open, close, true)),
            c if c == close => Some((open, close, false)),
            _ => None,
        })?;
    let (own, other) = if forward {
        (open, close)
    } else {
        (close, open)
    };
    let mut chars = rope.chars_at(if forward { index + 1 } else { index });
    if !forward {
        chars.reverse();
    }
    let mut depth = 1_usize;
    for (step, c) in chars.take(SCAN_LIMIT).enumerate() {
        if c == own {
            depth += 1;
        } else if c == other {
            depth -= 1;
            if depth == 0 {
                return Some(if forward {
                    index + 1 + step
                } else {
                    index - 1 - step
                });
            }
        }
    }
    None
}
