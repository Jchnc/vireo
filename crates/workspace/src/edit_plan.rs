//! What a workspace edit of an extension does to one file, worked out before anything changes:
//! the byte edits, and the lines they replace, for the preview the person confirms.

use ropey::Rope;
use vireo_editor_core::Edit;
use vireo_extensions::TextEdit;

/// A run of lines an edit replaces, with what takes their place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hunk {
    /// The first replaced line, from 1.
    pub line: usize,
    /// The lines as they are.
    pub removed: Vec<String>,
    /// The lines as they become.
    pub added: Vec<String>,
}

/// What an edit does to a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The changes, in byte offsets of the file as it is, in order.
    pub edits: Vec<Edit>,
    /// The lines they touch.
    pub hunks: Vec<Hunk>,
}

/// The plan for `edits` in `rope`, or why they cannot be applied: a position outside the
/// text, or edits that overlap.
pub(crate) fn plan(rope: &Rope, edits: &[TextEdit]) -> Result<Plan, String> {
    let mut changes = Vec::with_capacity(edits.len());
    for edit in edits {
        let start = offset(rope, edit.start)?;
        let end = offset(rope, edit.end)?;
        changes.push(Edit {
            range: start..end,
            text: edit.text.replace("\r\n", "\n"),
        });
    }
    changes.sort_by_key(|edit| (edit.range.start, edit.range.end));
    if changes
        .windows(2)
        .any(|pair| pair[1].range.start < pair[0].range.end)
    {
        return Err("the edits overlap".to_owned());
    }
    let hunks = hunks(rope, &changes);
    Ok(Plan {
        edits: changes,
        hunks,
    })
}

/// The byte offset of `position`, which must lie in the text.
fn offset(rope: &Rope, position: vireo_extensions::Position) -> Result<usize, String> {
    let line = position.line as usize;
    let outside = || format!("line {} is outside the file", line + 1);
    if line >= rope.len_lines() {
        return Err(outside());
    }
    let text = rope.line(line);
    let length = text.len_chars() - trailing_break(&text);
    let column = position.column as usize;
    if column > length {
        return Err(format!(
            "column {} is outside line {}",
            column + 1,
            line + 1
        ));
    }
    Ok(rope.char_to_byte(rope.line_to_char(line) + column))
}

/// How many characters of a line are its break.
fn trailing_break(line: &ropey::RopeSlice<'_>) -> usize {
    let text = line.to_string();
    if text.ends_with("\r\n") {
        2
    } else {
        usize::from(text.ends_with('\n') || text.ends_with('\r'))
    }
}

/// The text of `source` with `edits`, which are in order and do not overlap, applied.
pub(crate) fn apply(source: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    for edit in edits {
        out.push_str(&source[at..edit.range.start]);
        out.push_str(&edit.text);
        at = edit.range.end;
    }
    out.push_str(&source[at..]);
    out
}

/// The lines the edits touch, as removed and added lines: edits on one line or on lines next to
/// each other make one hunk.
fn hunks(rope: &Rope, edits: &[Edit]) -> Vec<Hunk> {
    let mut groups: Vec<(usize, usize, Vec<&Edit>)> = Vec::new();
    for edit in edits {
        let first = rope.byte_to_line(edit.range.start);
        let last = rope.byte_to_line(edit.range.end);
        match groups.last_mut() {
            Some((_, to, members)) if first <= *to + 1 => {
                *to = (*to).max(last);
                members.push(edit);
            }
            _ => groups.push((first, last, vec![edit])),
        }
    }
    groups
        .into_iter()
        .map(|(first, last, members)| {
            let from = rope.line_to_byte(first);
            let to = rope.line_to_byte(last + 1);
            let before = rope.byte_slice(from..to).to_string();
            let shifted: Vec<Edit> = members
                .into_iter()
                .map(|edit| Edit {
                    range: edit.range.start - from..edit.range.end - from,
                    text: edit.text.clone(),
                })
                .collect();
            let after = apply(&before, &shifted);
            Hunk {
                line: first + 1,
                removed: lines_of(&before),
                added: lines_of(&after),
            }
        })
        .collect()
}

fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use vireo_extensions::Position;

    use super::*;

    fn edit(from: (u32, u32), to: (u32, u32), text: &str) -> TextEdit {
        TextEdit {
            start: Position::new(from.0, from.1),
            end: Position::new(to.0, to.1),
            text: text.to_owned(),
        }
    }

    #[test]
    fn an_edit_becomes_a_hunk_of_the_lines_it_touches() {
        let rope = Rope::from_str("[package]\nversion = \"1.0.0\"\nname = \"x\"\n");
        let plan = plan(&rope, &[edit((1, 11), (1, 16), "1.1.0")]).expect("fits");
        assert_eq!(
            plan.hunks,
            [Hunk {
                line: 2,
                removed: vec!["version = \"1.0.0\"".to_owned()],
                added: vec!["version = \"1.1.0\"".to_owned()],
            }]
        );
        let text = rope.to_string();
        assert_eq!(
            apply(&text, &plan.edits),
            "[package]\nversion = \"1.1.0\"\nname = \"x\"\n"
        );
    }

    #[test]
    fn edits_on_neighbouring_lines_make_one_hunk_and_far_ones_two() {
        let rope = Rope::from_str("a\nb\nc\nd\ne\nf\n");
        let plan = plan(
            &rope,
            &[
                edit((4, 0), (4, 1), "E"),
                edit((0, 0), (0, 1), "A"),
                edit((1, 0), (1, 1), "B"),
            ],
        )
        .expect("fits");
        let lines: Vec<_> = plan.hunks.iter().map(|hunk| hunk.line).collect();
        assert_eq!(lines, [1, 5]);
        assert_eq!(plan.hunks[0].removed, ["a", "b"]);
        assert_eq!(plan.hunks[0].added, ["A", "B"]);
    }

    #[test]
    fn an_insert_that_adds_a_line_is_an_added_line() {
        let rope = Rope::from_str("a\nb\n");
        let plan = plan(&rope, &[edit((1, 0), (1, 0), "new\n")]).expect("fits");
        assert_eq!(plan.hunks[0].removed, ["b"]);
        assert_eq!(plan.hunks[0].added, ["new", "b"]);
    }

    #[test]
    fn positions_outside_the_file_and_overlaps_are_refused() {
        let rope = Rope::from_str("abc\ndef\n");
        assert!(plan(&rope, &[edit((5, 0), (5, 0), "x")]).is_err());
        assert!(plan(&rope, &[edit((0, 4), (0, 4), "x")]).is_err());
        let overlap = plan(
            &rope,
            &[edit((0, 0), (0, 2), "x"), edit((0, 1), (0, 3), "y")],
        );
        assert_eq!(overlap, Err("the edits overlap".to_owned()));
        // The end of a line is a place.
        assert!(plan(&rope, &[edit((0, 3), (0, 3), "!")]).is_ok());
    }

    #[test]
    fn carriage_returns_do_not_count_as_columns() {
        let rope = Rope::from_str("abc\r\ndef\r\n");
        assert!(plan(&rope, &[edit((0, 3), (0, 3), "!")]).is_ok());
        assert!(plan(&rope, &[edit((0, 4), (0, 4), "!")]).is_err());
    }
}
