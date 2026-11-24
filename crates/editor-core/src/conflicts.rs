//! Merge conflicts: finding the marker lines git leaves in a file, and resolving them.
//!
//! A conflict is the stretch of lines between `<<<<<<<` and `>>>>>>>`, split in two by `=======`
//! (and, with `merge.conflictStyle = diff3`, with the common ancestor between `|||||||` and
//! `=======`). Markers only count at the start of a line, as git writes them.
//!
//! Finding conflicts reads every line, so callers ask [`has_start_marker`] first, which is a plain
//! substring search, and only parse text that passed.

use std::borrow::Cow;
use std::ops::Range;

use ropey::Rope;

use crate::buffer::Edit;

/// Characters in a marker, as git writes them by default.
const MARKER_LEN: usize = 7;
const START: &str = "<<<<<<<";

/// One conflict, as the lines of its markers. Lines are counted from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The `<<<<<<<` line.
    pub start: usize,
    /// The `|||||||` line of a diff3 conflict.
    pub ancestor: Option<usize>,
    /// The `=======` line.
    pub separator: usize,
    /// The `>>>>>>>` line.
    pub end: usize,
    /// What follows `<<<<<<<`: usually `HEAD`, or the name of the branch merged into.
    pub current_label: String,
    /// What follows `>>>>>>>`: the name of the branch or commit being merged in.
    pub incoming_label: String,
}

/// How to settle a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Keep the lines of the side that was checked out.
    Current,
    /// Keep the lines of the side being merged in.
    Incoming,
    /// Keep both, the current lines first.
    Both,
}

impl Conflict {
    /// Every line of the conflict, markers included.
    #[must_use]
    pub fn lines(&self) -> Range<usize> {
        self.start..self.end + 1
    }

    /// The lines of the current side, without markers.
    #[must_use]
    pub fn current(&self) -> Range<usize> {
        self.start + 1..self.ancestor.unwrap_or(self.separator)
    }

    /// The lines of the common ancestor, which only a diff3 conflict has.
    #[must_use]
    pub fn ancestor_lines(&self) -> Option<Range<usize>> {
        self.ancestor.map(|ancestor| ancestor + 1..self.separator)
    }

    /// The lines of the incoming side, without markers.
    #[must_use]
    pub fn incoming(&self) -> Range<usize> {
        self.separator + 1..self.end
    }

    /// The edit that settles this conflict in `rope`, the text the conflict was found in: it
    /// replaces every line of the conflict with the ones `how` keeps, line endings as they are.
    #[must_use]
    pub fn resolve(&self, rope: &Rope, how: Resolution) -> Edit {
        let range = line_start(rope, self.start)..line_start(rope, self.end + 1);
        let mut text = String::new();
        let sides = match how {
            Resolution::Current => [Some(self.current()), None],
            Resolution::Incoming => [Some(self.incoming()), None],
            Resolution::Both => [Some(self.current()), Some(self.incoming())],
        };
        for lines in sides.into_iter().flatten() {
            text.extend(
                rope.byte_slice(line_start(rope, lines.start)..line_start(rope, lines.end))
                    .chunks(),
            );
        }
        Edit { range, text }
    }
}

/// The edits that settle every conflict of `conflicts` the same way, which together are one undo
/// step when applied at once.
#[must_use]
pub fn resolve_all(rope: &Rope, conflicts: &[Conflict], how: Resolution) -> Vec<Edit> {
    conflicts
        .iter()
        .map(|conflict| conflict.resolve(rope, how))
        .collect()
}

/// Byte offset where line `line` starts; the end of the text for a line past it.
fn line_start(rope: &Rope, line: usize) -> usize {
    if line >= rope.len_lines() {
        rope.len_bytes()
    } else {
        rope.line_to_byte(line)
    }
}

/// Whether `text` holds a `<<<<<<<` at all, which is the cheap test of whether it can hold a
/// conflict.
#[must_use]
pub fn has_start_marker(text: &str) -> bool {
    text.contains(START)
}

/// [`has_start_marker`] for a rope, without making a string of it. The marker may straddle two
/// chunks.
#[must_use]
pub fn rope_has_start_marker(rope: &Rope) -> bool {
    let needle = START.as_bytes();
    let mut carry: Vec<u8> = Vec::with_capacity(2 * MARKER_LEN);
    for chunk in rope.chunks() {
        if chunk.contains(START) {
            return true;
        }
        let bytes = chunk.as_bytes();
        if !carry.is_empty() {
            carry.extend_from_slice(&bytes[..bytes.len().min(MARKER_LEN - 1)]);
            if carry.windows(MARKER_LEN).any(|window| window == needle) {
                return true;
            }
        }
        carry.clear();
        carry.extend_from_slice(&bytes[bytes.len().saturating_sub(MARKER_LEN - 1)..]);
    }
    false
}

/// The conflicts in `text`.
#[must_use]
pub fn find_in_text(text: &str) -> Vec<Conflict> {
    find(text.split_inclusive('\n'))
}

/// The conflicts in `rope`.
#[must_use]
pub fn find_in_rope(rope: &Rope) -> Vec<Conflict> {
    find(rope.lines().map(|line| match line.as_str() {
        Some(text) => Cow::Borrowed(text),
        None => Cow::Owned(line.to_string()),
    }))
}

/// A conflict whose markers have not all been seen.
struct Open {
    start: usize,
    label: String,
    ancestor: Option<usize>,
    separator: Option<usize>,
}

/// The conflicts among `lines`, which may keep their line endings.
///
/// Whatever is not a complete conflict is left out: a `<<<<<<<` without a `=======` and a
/// `>>>>>>>` after it is a stray line, and another `<<<<<<<` before the end starts over, since
/// git never nests conflicts.
pub fn find<L: AsRef<str>>(lines: impl IntoIterator<Item = L>) -> Vec<Conflict> {
    let mut found = Vec::new();
    let mut open: Option<Open> = None;
    for (index, line) in lines.into_iter().enumerate() {
        let Some((marker, label)) = classify(line.as_ref()) else {
            continue;
        };
        match (marker, &mut open) {
            (Marker::Start, _) => {
                open = Some(Open {
                    start: index,
                    label: label.to_owned(),
                    ancestor: None,
                    separator: None,
                });
            }
            (Marker::Ancestor, Some(conflict))
                if conflict.ancestor.is_none() && conflict.separator.is_none() =>
            {
                conflict.ancestor = Some(index);
            }
            (Marker::Separator, Some(conflict)) if conflict.separator.is_none() => {
                conflict.separator = Some(index);
            }
            (Marker::End, slot) => {
                if let Some(Open {
                    start,
                    label: current_label,
                    ancestor,
                    separator: Some(separator),
                }) = slot.take()
                {
                    found.push(Conflict {
                        start,
                        ancestor,
                        separator,
                        end: index,
                        current_label,
                        incoming_label: label.to_owned(),
                    });
                }
            }
            _ => {}
        }
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Marker {
    Start,
    Ancestor,
    Separator,
    End,
}

/// What kind of marker `line` is, and the text after it. A marker is seven of its character at
/// the very start of the line, then the end of the line or a space or tab; a `=======` has no
/// label.
fn classify(line: &str) -> Option<(Marker, &str)> {
    let line = line.trim_end_matches(['\n', '\r']);
    let marker = match line.as_bytes().first()? {
        b'<' => Marker::Start,
        b'|' => Marker::Ancestor,
        b'>' => Marker::End,
        b'=' => Marker::Separator,
        _ => return None,
    };
    let rest = line.get(MARKER_LEN..)?;
    let character = line.as_bytes()[0];
    if line.as_bytes()[..MARKER_LEN]
        .iter()
        .any(|b| *b != character)
    {
        return None;
    }
    let label = match rest.as_bytes().first() {
        None => "",
        Some(b' ' | b'\t') => rest.trim(),
        Some(_) => return None,
    };
    // Git writes the separator bare; anything after it means the line is something else.
    if marker == Marker::Separator && !label.is_empty() {
        return None;
    }
    Some((marker, label))
}

#[cfg(test)]
mod tests;
