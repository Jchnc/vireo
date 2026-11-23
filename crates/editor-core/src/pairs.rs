//! Brackets and quotes: what closes what, and finding a bracket's partner.

use std::ops::Range;

use ropey::Rope;

// Far enough for any real block, short enough that an unbalanced bracket in
// a huge file cannot stall the UI thread.
const SCAN_LIMIT: usize = 100_000;

/// The closer typed for `open`, for brackets only.
pub(crate) fn bracket_close(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

pub(crate) fn is_closing_bracket(c: char) -> bool {
    matches!(c, ')' | ']' | '}')
}

pub(crate) fn is_quote(c: char) -> bool {
    matches!(c, '"' | '\'' | '`')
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
pub(crate) fn empty_pair_around(rope: &Rope, offset: usize) -> Option<Range<usize>> {
    let before = char_before(rope, offset)?;
    let after = char_after(rope, offset)?;
    let pair = bracket_close(before) == Some(after) || (is_quote(before) && before == after);
    pair.then(|| offset - before.len_utf8()..offset + after.len_utf8())
}

/// The bracket next to `offset` and its partner, as byte offsets.
///
/// A bracket right before `offset` wins over one right after it; when the
/// preferred one has no partner the other is tried.
pub(crate) fn matching_bracket(rope: &Rope, offset: usize) -> Option<(usize, usize)> {
    let at = rope.byte_to_char(offset.min(rope.len_bytes()));
    let after = (at < rope.len_chars()).then_some(at);
    [at.checked_sub(1), after]
        .into_iter()
        .flatten()
        .find_map(|index| {
            let partner = partner_of(rope, index)?;
            Some((rope.char_to_byte(index), rope.char_to_byte(partner)))
        })
}

/// Char index of the bracket matching the one at `index`.
///
/// Only brackets of the same kind are counted, so a stray `]` inside
/// parentheses does not hide the `)`.
fn partner_of(rope: &Rope, index: usize) -> Option<usize> {
    let (open, close, forward) = match rope.char(index) {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        '}' => ('{', '}', false),
        _ => return None,
    };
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
