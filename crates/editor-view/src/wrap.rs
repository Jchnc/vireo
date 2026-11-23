//! Soft wrapping: where long lines break into rows, and which row each line
//! starts on.

use ropey::{Rope, RopeSlice};
use unicode_width::UnicodeWidthChar;
use vireo_editor_core::{
    Buffer, TextChange, display_column, document_end, offset_at_display_column,
};

use crate::geometry::MAX_SHAPED_BYTES;
use crate::inlays::{Inlays, LineHint};

/// Where a row after the first one of a line starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Break {
    /// Byte index in the display text, hints included.
    pub display: usize,
    /// Display column of the source text from the start of the line, hints
    /// left out.
    pub column: usize,
}

/// Breaks of a line, given as its characters without the line break, into
/// rows of at most `columns` columns. `hints` are the line's inlay hints;
/// they take room like text, and a hint is never split.
///
/// Rows break before a word that follows a space, so words stay whole, and
/// only a word longer than a row is cut. Spaces hang past the edge rather
/// than start a row, up to a second row's worth.
pub(crate) fn breaks(
    chars: impl Iterator<Item = char>,
    tab_width: usize,
    columns: usize,
    hints: &[LineHint],
) -> Vec<Break> {
    let mut out = Vec::new();
    each_break(chars, tab_width, columns, hints, |at| out.push(at));
    out
}

/// A place in a line.
#[derive(Clone, Copy, Default)]
struct Spot {
    /// Byte index in the display text.
    display: usize,
    /// Display column of the source text, hints left out.
    column: usize,
    /// Display column with the hints before it counted.
    visual: usize,
}

/// Lays out units of text in rows as they come.
struct Wrapper {
    columns: usize,
    at: Spot,
    row_start: Spot,
    word_start: Option<Spot>,
    after_space: bool,
}

impl Wrapper {
    /// Adds a unit of `visual` columns and `bytes` display bytes, of which
    /// `source` columns come from the text itself. Calls `found` when the
    /// unit starts a row.
    fn place(
        &mut self,
        visual: usize,
        source: usize,
        bytes: usize,
        space: bool,
        found: &mut impl FnMut(Break),
    ) {
        let here = self.at;
        if self.after_space && !space {
            self.word_start = Some(here);
        }
        let used = here.visual - self.row_start.visual;
        if used + visual > self.columns
            && here.display > self.row_start.display
            && (!space || used >= 2 * self.columns)
        {
            let at = self
                .word_start
                .filter(|start| start.display > self.row_start.display)
                .unwrap_or(here);
            found(Break {
                display: at.display,
                column: at.column,
            });
            self.row_start = at;
            self.word_start = None;
        }
        self.at.display += bytes;
        self.at.column += source;
        self.at.visual += visual;
        self.after_space = space;
    }
}

/// Calls `found` with each break [`breaks`] would return.
fn each_break(
    chars: impl Iterator<Item = char>,
    tab_width: usize,
    columns: usize,
    hints: &[LineHint],
    mut found: impl FnMut(Break),
) {
    let tab_width = tab_width.max(1);
    let mut wrapper = Wrapper {
        columns: columns.max(1),
        at: Spot::default(),
        row_start: Spot::default(),
        word_start: None,
        after_space: false,
    };
    let mut pending = hints.iter().peekable();
    let mut source = 0;
    for ch in chars.map(Some).chain(std::iter::once(None)) {
        let end = ch.is_none_or(|ch| ch == '\n');
        if !end && wrapper.at.display >= MAX_SHAPED_BYTES {
            break;
        }
        // Hints anchored here come before the character, as they are shown.
        while let Some(hint) = pending.next_if(|hint| hint.column <= source) {
            wrapper.place(hint.width, 0, hint.text.len(), false, &mut found);
            // The padding after a hint lets the text after it start a row.
            wrapper.after_space = hint.text.ends_with(' ');
        }
        let Some(ch) = ch.filter(|_| !end) else {
            break;
        };
        let (width, bytes, space) = if ch == '\t' {
            let width = tab_width - wrapper.at.column % tab_width;
            (width, width, true)
        } else {
            (ch.width().unwrap_or(0), ch.len_utf8(), ch == ' ')
        };
        wrapper.place(width, width, bytes, space, &mut found);
        source += ch.len_utf8();
    }
}

/// Rows a line takes when wrapped at `columns`.
fn row_count(line: RopeSlice<'_>, tab_width: usize, columns: usize, hints: &[LineHint]) -> usize {
    // A line with fewer bytes than columns fits even if every byte were a
    // tab, which spares scanning most lines.
    if hints.is_empty() && line.len_bytes().saturating_mul(tab_width.max(1)) <= columns {
        return 1;
    }
    let mut rows = 1;
    each_break(line.chars(), tab_width, columns, hints, |_| rows += 1);
    rows
}

/// Columns at which each row of line `row` starts, the first being 0.
pub(crate) fn row_starts(
    rope: &Rope,
    row: usize,
    tab_width: usize,
    columns: usize,
    inlays: &Inlays,
) -> Vec<usize> {
    let hints = inlays.line(rope, row);
    let mut starts = vec![0];
    starts.extend(
        breaks(rope.line(row).chars(), tab_width, columns, &hints)
            .iter()
            .map(|at| at.column),
    );
    starts
}

/// One row up or down through wrapped rows, keeping the goal column within
/// the row; returns the new offset and goal, as the editor's vertical moves
/// do.
pub(crate) fn move_visually(
    rope: &Rope,
    head: usize,
    goal: Option<usize>,
    up: bool,
    tab_width: usize,
    columns: usize,
    inlays: &Inlays,
) -> (usize, usize) {
    let line = rope.byte_to_line(head);
    let column = display_column(rope, head, tab_width);
    let starts = row_starts(rope, line, tab_width, columns, inlays);
    let sub = starts.partition_point(|start| *start <= column).max(1) - 1;
    let goal = goal.unwrap_or(column - starts[sub]);
    let (line, starts, sub) = if up {
        if sub > 0 {
            (line, starts, sub - 1)
        } else if line == 0 {
            return (0, goal);
        } else {
            let starts = row_starts(rope, line - 1, tab_width, columns, inlays);
            let last = starts.len() - 1;
            (line - 1, starts, last)
        }
    } else if sub + 1 < starts.len() {
        (line, starts, sub + 1)
    } else if line + 1 >= rope.len_lines() {
        return (document_end(rope), goal);
    } else {
        (
            line + 1,
            row_starts(rope, line + 1, tab_width, columns, inlays),
            0,
        )
    };
    let mut target = starts[sub] + goal;
    if let Some(next) = starts.get(sub + 1) {
        // Stay on the row: its end is the next row's start.
        target = target.min(next.saturating_sub(1));
    }
    (
        offset_at_display_column(rope, line, target, tab_width),
        goal,
    )
}

/// Rows of every line when wrapping, kept up to date through edits.
#[derive(Default)]
pub(crate) struct WrapMap {
    /// `(columns, tab width)` while wrapping.
    wrap: Option<(usize, usize)>,
    version: u64,
    /// Generation of the inlay hints the rows were measured with.
    hints: u64,
    line_count: usize,
    /// Rows of each line; `UNKNOWN` until measured.
    rows: Vec<u32>,
    /// First row of each line, then the total.
    starts: Vec<usize>,
}

const UNKNOWN: u32 = u32::MAX;

impl WrapMap {
    /// Brings the map up to `buffer` wrapped at `columns` (`None` when not
    /// wrapping) with the room `inlays` take. Only lines edited since the
    /// last call are measured again, unless the hints changed.
    pub(crate) fn update(
        &mut self,
        buffer: &Buffer,
        columns: Option<usize>,
        tab_width: usize,
        inlays: &Inlays,
    ) {
        let wrap = columns.map(|columns| (columns.max(1), tab_width.max(1)));
        let version = buffer.version();
        let line_count = buffer.line_count();
        if wrap.is_none() {
            self.wrap = None;
            self.rows = Vec::new();
            self.starts = Vec::new();
            self.line_count = line_count;
            return;
        }
        let current = self.wrap == wrap
            && self.rows.len() == self.line_count
            && self.hints == inlays.generation();
        if current && self.version == version {
            return;
        }
        let spliced = current
            && buffer
                .changes_since(self.version)
                .is_some_and(|changes| self.splice(&changes, line_count));
        if !spliced {
            self.rows = vec![UNKNOWN; line_count];
        }
        let Some((columns, tab_width)) = wrap else {
            return;
        };
        let rope = buffer.rope();
        for (line, rows) in self.rows.iter_mut().enumerate() {
            if *rows == UNKNOWN {
                let hints = inlays.line(rope, line);
                *rows = u32::try_from(row_count(rope.line(line), tab_width, columns, &hints))
                    .unwrap_or(u32::MAX - 1);
            }
        }
        self.starts.clear();
        self.starts.reserve(line_count + 1);
        let mut total = 0;
        for rows in &self.rows {
            self.starts.push(total);
            total += *rows as usize;
        }
        self.starts.push(total);
        self.wrap = wrap;
        self.version = version;
        self.hints = inlays.generation();
        self.line_count = line_count;
    }

    /// Marks the lines `changes` touched as unmeasured; false when the
    /// result does not match the text, which then needs a full measure.
    fn splice(&mut self, changes: &[TextChange], line_count: usize) -> bool {
        for change in changes {
            let start = change.start_point.row;
            let old_end = change.old_end_point.row;
            let new_end = change.new_end_point.row;
            if start > old_end || old_end >= self.rows.len() {
                return false;
            }
            self.rows.splice(
                start..=old_end,
                std::iter::repeat_n(UNKNOWN, new_end - start + 1),
            );
        }
        self.rows.len() == line_count
    }

    /// The columns rows wrap at, while wrapping.
    pub(crate) fn columns(&self) -> Option<usize> {
        self.wrap.map(|(columns, _)| columns)
    }

    /// Rows in the whole text.
    pub(crate) fn total(&self) -> usize {
        self.starts.last().copied().unwrap_or(self.line_count)
    }

    /// The row line `line` starts on.
    pub(crate) fn start_of(&self, line: usize) -> usize {
        if self.wrap.is_none() {
            return line;
        }
        self.starts
            .get(line)
            .copied()
            .unwrap_or_else(|| self.total())
    }

    /// Rows line `line` takes.
    pub(crate) fn rows_of(&self, line: usize) -> usize {
        self.start_of(line + 1) - self.start_of(line)
    }

    /// The line on `row` and which of its rows that is.
    pub(crate) fn locate(&self, row: usize) -> (usize, usize) {
        if self.wrap.is_none() {
            return (row, 0);
        }
        let lines = self.starts.len().saturating_sub(1);
        let line = self
            .starts
            .partition_point(|start| *start <= row)
            .saturating_sub(1)
            .min(lines.saturating_sub(1));
        (line, row - self.starts.get(line).copied().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Edit;

    use crate::inlays::{InlayHint, InlayKind};

    use super::*;

    fn starts(text: &str, columns: usize) -> Vec<usize> {
        breaks(text.chars(), 4, columns, &[])
            .iter()
            .map(|at| at.display)
            .collect()
    }

    #[test]
    fn breaks_before_words() {
        // "hello world again" at 12: "hello world " / "again".
        assert_eq!(starts("hello world again", 12), vec![12]);
        assert_eq!(starts("short", 12), Vec::<usize>::new());
    }

    #[test]
    fn long_words_are_cut() {
        assert_eq!(starts("abcdefghij", 4), vec![4, 8]);
    }

    #[test]
    fn spaces_hang_past_the_edge() {
        // The spaces stay on the first row; the next word starts the second.
        assert_eq!(starts("abc   def", 4), vec![6]);
    }

    #[test]
    fn tabs_and_wide_characters_count_their_columns() {
        let at = breaks("\tab cd".chars(), 4, 6, &[]);
        assert_eq!(
            at,
            vec![Break {
                display: 7,
                column: 7
            }]
        );
        assert_eq!(starts("日本語日本語", 4), vec![6, 12]);
    }

    fn buffer(text: &str) -> Buffer {
        Buffer::new(text)
    }

    fn hint(offset: usize, label: &str, kind: InlayKind) -> InlayHint {
        InlayHint {
            offset,
            label: label.to_owned(),
            kind,
            padding_left: false,
            padding_right: false,
        }
    }

    fn inlays(buffer: &Buffer, hints: Vec<InlayHint>) -> Inlays {
        let mut inlays = Inlays::default();
        inlays.set(buffer, buffer.version(), hints);
        inlays
    }

    /// Display bytes where rows start in line `row`, hints counted.
    fn hinted_starts(buffer: &Buffer, inlays: &Inlays, row: usize, columns: usize) -> Vec<Break> {
        let hints = inlays.line(buffer.rope(), row);
        breaks(buffer.line(row).chars(), 4, columns, &hints)
    }

    #[test]
    fn hints_take_room_and_move_the_breaks() {
        // "let a = b;" fits in 10 columns, but the hint after `a` takes four
        // of them, so `=` starts a second row.
        let buffer = buffer(
            "let a = b;
",
        );
        let inlays = inlays(&buffer, vec![hint(5, ": u8", InlayKind::Type)]);
        let at = hinted_starts(&buffer, &inlays, 0, 10);
        // The display text is "let a: u8 = b;": the break is at display
        // byte 10 while the source column of `=` is 6.
        assert_eq!(
            at,
            [Break {
                display: 10,
                column: 6
            }]
        );
        assert_eq!(starts("let a = b;", 10), Vec::<usize>::new());
    }

    #[test]
    fn a_hint_is_never_split_and_leads_a_row_when_it_must() {
        let buffer = buffer(
            "ab cd
",
        );
        let inlays = inlays(&buffer, vec![hint(3, "name:", InlayKind::Parameter)]);
        // Rows of 6: the hint does not fit after "ab " so it starts a row,
        // and `cd` joins it only until the row is full.
        let at = hinted_starts(&buffer, &inlays, 0, 6);
        assert_eq!(
            at,
            [
                Break {
                    display: 3,
                    column: 3
                },
                Break {
                    display: 9,
                    column: 4
                }
            ]
        );
    }

    #[test]
    fn padding_after_a_hint_lets_the_next_word_start_a_row() {
        let buffer = buffer(
            "ab cd
",
        );
        let mut padded = hint(3, "name:", InlayKind::Parameter);
        padded.padding_right = true;
        let inlays = inlays(&buffer, vec![padded]);
        let at = hinted_starts(&buffer, &inlays, 0, 6);
        assert_eq!(
            at,
            [
                Break {
                    display: 3,
                    column: 3
                },
                Break {
                    display: 9,
                    column: 3
                }
            ]
        );
    }

    #[test]
    fn map_counts_rows_and_locates_them() {
        let buffer = buffer("abc\nabcdefghij\nx");
        let mut map = WrapMap::default();
        map.update(&buffer, Some(4), 4, &Inlays::default());
        assert_eq!(map.total(), 5);
        assert_eq!(map.start_of(1), 1);
        assert_eq!(map.start_of(2), 4);
        assert_eq!(map.rows_of(1), 3);
        assert_eq!(map.locate(0), (0, 0));
        assert_eq!(map.locate(3), (1, 2));
        assert_eq!(map.locate(4), (2, 0));
        map.update(&buffer, None, 4, &Inlays::default());
        assert_eq!(
            (map.total(), map.start_of(2), map.locate(2)),
            (3, 2, (2, 0))
        );
    }

    #[test]
    fn edits_remeasure_only_what_changed() {
        let mut buffer = buffer("a\nb\nc");
        let mut map = WrapMap::default();
        map.update(&buffer, Some(4), 4, &Inlays::default());
        assert_eq!(map.total(), 3);
        buffer
            .edit(vec![Edit {
                range: 2..3,
                text: "abcdefgh\nz\ny".to_owned(),
            }])
            .expect("valid edit");
        map.update(&buffer, Some(4), 4, &Inlays::default());
        let fresh = {
            let mut map = WrapMap::default();
            map.update(&buffer, Some(4), 4, &Inlays::default());
            map.starts
        };
        assert_eq!(map.starts, fresh);
        assert_eq!(map.total(), 6);
    }

    #[test]
    fn rows_agree_with_the_breaks_of_every_line_with_hints() {
        let text = "let first = compute(alpha, beta);\nshort\n\twith tab and more words here\n\n";
        let mut buffer = buffer(text);
        let hints = vec![
            hint(9, ": Vec<String>", InlayKind::Type),
            hint(21, "left:", InlayKind::Parameter),
            hint(28, "right:", InlayKind::Parameter),
            hint(33, "// end", InlayKind::Other),
            hint(40, ": u8", InlayKind::Type),
            hint(text.len() - 1, "p:", InlayKind::Parameter),
        ];
        let mut inlays = inlays(&buffer, hints);
        let mut map = WrapMap::default();
        for columns in [6, 12, 20, 30, 80] {
            map.update(&buffer, Some(columns), 4, &inlays);
            for row in 0..buffer.line_count() {
                assert_eq!(
                    map.rows_of(row),
                    hinted_starts(&buffer, &inlays, row, columns).len() + 1,
                    "line {row} at {columns} columns"
                );
            }
        }
        // Hints that arrive later remeasure lines that no edit touched.
        let plain = {
            let mut plain = WrapMap::default();
            plain.update(&buffer, Some(20), 4, &Inlays::default());
            plain.total()
        };
        map.update(&buffer, Some(20), 4, &Inlays::default());
        assert_eq!(map.total(), plain);
        inlays.set(
            &buffer,
            buffer.version(),
            vec![hint(0, "a very long label indeed", InlayKind::Other)],
        );
        map.update(&buffer, Some(20), 4, &inlays);
        assert!(map.total() > plain);
        // And edits keep following them.
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "x\n".to_owned(),
            }])
            .expect("valid edit");
        inlays.sync(&buffer);
        map.update(&buffer, Some(20), 4, &inlays);
        let fresh = {
            let mut fresh = WrapMap::default();
            fresh.update(&buffer, Some(20), 4, &inlays);
            fresh.starts
        };
        assert_eq!(map.starts, fresh);
    }

    #[test]
    fn vertical_moves_walk_wrapped_rows() {
        let rope = Rope::from_str("abcdefghij\nxy");
        let none = Inlays::default();
        // Rows: "abcd" "efgh" "ij" / "xy".
        let (offset, goal) = move_visually(&rope, 1, None, false, 4, 4, &none);
        assert_eq!((offset, goal), (5, 1));
        let (offset, _) = move_visually(&rope, offset, Some(goal), false, 4, 4, &none);
        assert_eq!(offset, 9);
        let (offset, _) = move_visually(&rope, offset, Some(goal), false, 4, 4, &none);
        assert_eq!(offset, 12);
        let (offset, _) = move_visually(&rope, offset, Some(goal), true, 4, 4, &none);
        assert_eq!(offset, 9);
        // A goal past the end of a row stops before the next row starts.
        let (offset, _) = move_visually(&rope, 1, Some(9), false, 4, 4, &none);
        assert_eq!(offset, 7);
        let (offset, _) = move_visually(&rope, 0, None, true, 4, 4, &none);
        assert_eq!(offset, 0);
    }

    #[test]
    fn vertical_moves_follow_the_rows_hints_make() {
        let buffer = buffer("ab cd\nxy");
        // Rows of 4 without hints: "ab " "cd". With a 2-column hint before
        // `cd` the second row starts at the hint, still at source column 3.
        let inlays = inlays(&buffer, vec![hint(3, "p:", InlayKind::Parameter)]);
        let rope = buffer.rope();
        let (offset, goal) = move_visually(rope, 0, None, false, 4, 4, &inlays);
        assert_eq!((offset, goal), (3, 0));
        let (offset, _) = move_visually(rope, offset, Some(goal), true, 4, 4, &inlays);
        assert_eq!(offset, 0);
    }
}
