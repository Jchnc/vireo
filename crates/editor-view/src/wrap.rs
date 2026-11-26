//! Soft wrapping: where long lines break into rows, and moving the cursor
//! through them.

use ropey::{Rope, RopeSlice};
use unicode_width::UnicodeWidthChar;
use vireo_editor_core::{display_column, document_end, offset_at_display_column};

use crate::geometry::MAX_SHAPED_BYTES;
use crate::inlays::{Inlays, LineHint};
use crate::rows::HiddenLines;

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
    // The text a chip stands for, which takes no room.
    let mut hidden_until = 0;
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
            hidden_until = hidden_until.max(hint.column + hint.replaces);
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
        if source < hidden_until {
            wrapper.at.column += width;
        } else {
            wrapper.place(width, width, bytes, space, &mut found);
        }
        source += ch.len_utf8();
    }
}

/// Rows a line takes when wrapped at `columns`.
pub(crate) fn row_count(
    line: RopeSlice<'_>,
    tab_width: usize,
    columns: usize,
    hints: &[LineHint],
) -> usize {
    // A line with fewer bytes than columns fits even if every byte were a
    // tab, which spares scanning most lines.
    if hints.is_empty() && line.len_bytes().saturating_mul(tab_width.max(1)) <= columns {
        return 1;
    }
    let mut rows = 1;
    each_break(line.chars(), tab_width, columns, hints, |_| rows += 1);
    rows
}

/// Columns at which each row of line `row` starts, the first being 0. A line
/// is one row when not wrapping, which is when `columns` is `None`.
pub(crate) fn row_starts(
    rope: &Rope,
    row: usize,
    tab_width: usize,
    columns: Option<usize>,
    inlays: &Inlays,
) -> Vec<usize> {
    let mut starts = vec![0];
    if let Some(columns) = columns {
        let hints = inlays.line(rope, row);
        starts.extend(
            breaks(rope.line(row).chars(), tab_width, columns, &hints)
                .iter()
                .map(|at| at.column),
        );
    }
    starts
}

/// How the text is laid out in rows, for moving through them.
pub(crate) struct Rows<'a> {
    pub tab_width: usize,
    /// Columns rows wrap at, when wrapping.
    pub columns: Option<usize>,
    pub inlays: &'a Inlays,
    /// Lines folded away, which a move steps over.
    pub hidden: &'a HiddenLines,
}

/// One row up or down through wrapped rows, keeping the goal column within
/// the row and stepping over folded lines; returns the new offset and goal,
/// as the editor's vertical moves do.
pub(crate) fn move_visually(
    rope: &Rope,
    head: usize,
    goal: Option<usize>,
    up: bool,
    rows: &Rows<'_>,
) -> (usize, usize) {
    let Rows {
        tab_width,
        columns,
        inlays,
        hidden,
    } = *rows;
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
            let line = hidden.prev_visible(line - 1);
            let starts = row_starts(rope, line, tab_width, columns, inlays);
            let last = starts.len() - 1;
            (line, starts, last)
        }
    } else if sub + 1 < starts.len() {
        (line, starts, sub + 1)
    } else {
        let next = hidden.next_visible(line + 1);
        if next >= rope.len_lines() {
            // Nothing shows below: the end of the last line that does.
            let end = if line + 1 >= rope.len_lines() {
                document_end(rope)
            } else {
                offset_at_display_column(rope, line, usize::MAX, tab_width)
            };
            return (end, goal);
        }
        (next, row_starts(rope, next, tab_width, columns, inlays), 0)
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

#[cfg(test)]
mod tests {
    use vireo_editor_core::Buffer;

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

    /// `columns` is where rows wrap, if they do; `hidden` the folded lines.
    fn layout<'a>(columns: Option<usize>, inlays: &'a Inlays, hidden: &'a HiddenLines) -> Rows<'a> {
        Rows {
            tab_width: 4,
            columns,
            inlays,
            hidden,
        }
    }

    #[test]
    fn vertical_moves_walk_wrapped_rows() {
        let rope = Rope::from_str("abcdefghij\nxy");
        let (none, shown) = (Inlays::default(), HiddenLines::default());
        let rows = layout(Some(4), &none, &shown);
        // Rows: "abcd" "efgh" "ij" / "xy".
        let (offset, goal) = move_visually(&rope, 1, None, false, &rows);
        assert_eq!((offset, goal), (5, 1));
        let (offset, _) = move_visually(&rope, offset, Some(goal), false, &rows);
        assert_eq!(offset, 9);
        let (offset, _) = move_visually(&rope, offset, Some(goal), false, &rows);
        assert_eq!(offset, 12);
        let (offset, _) = move_visually(&rope, offset, Some(goal), true, &rows);
        assert_eq!(offset, 9);
        // A goal past the end of a row stops before the next row starts.
        let (offset, _) = move_visually(&rope, 1, Some(9), false, &rows);
        assert_eq!(offset, 7);
        let (offset, _) = move_visually(&rope, 0, None, true, &rows);
        assert_eq!(offset, 0);
    }

    #[test]
    fn vertical_moves_follow_the_rows_hints_make() {
        let buffer = buffer("ab cd\nxy");
        // Rows of 4 without hints: "ab " "cd". With a 2-column hint before
        // `cd` the second row starts at the hint, still at source column 3.
        let inlays = inlays(&buffer, vec![hint(3, "p:", InlayKind::Parameter)]);
        let shown = HiddenLines::default();
        let rows = layout(Some(4), &inlays, &shown);
        let rope = buffer.rope();
        let (offset, goal) = move_visually(rope, 0, None, false, &rows);
        assert_eq!((offset, goal), (3, 0));
        let (offset, _) = move_visually(rope, offset, Some(goal), true, &rows);
        assert_eq!(offset, 0);
    }

    #[test]
    fn vertical_moves_step_over_folded_lines() {
        // Lines 1 and 2 are folded into line 0.
        let rope = Rope::from_str("abcd\nxx\nyy\nefghij\nz");
        let (none, folded) = (Inlays::default(), HiddenLines::new(std::iter::once(1..3)));
        let rows = layout(None, &none, &folded);
        let (offset, goal) = move_visually(&rope, 2, None, false, &rows);
        assert_eq!((rope.byte_to_line(offset), goal), (3, 2));
        assert_eq!(offset, rope.line_to_byte(3) + 2);
        // And back up, keeping the goal column.
        let (offset, _) = move_visually(&rope, offset, Some(goal), true, &rows);
        assert_eq!(offset, 2);
        // Folded to the end: nothing below shows, so the line's end it is.
        let tail = HiddenLines::new(std::iter::once(1..5));
        let rows = layout(None, &none, &tail);
        let (offset, _) = move_visually(&rope, 1, None, false, &rows);
        assert_eq!(offset, 4);
        let (offset, _) = move_visually(&rope, 0, None, true, &rows);
        assert_eq!(offset, 0);
    }

    #[test]
    fn the_words_of_a_chip_take_no_room_in_a_row() {
        use crate::inlays::{Chip, ChipLook, ChipTone, Inlays};
        use vireo_ui::gpui::{SharedString, hsla};
        // Without the chip the long link would break the line twice.
        let text =
            "see [main.rs:3](<vireo-ref:a/main.rs?line=3&anchor=fn main>) and more words here";
        let buffer = Buffer::new(text);
        let mut inlays = Inlays::default();
        inlays.set_chips(
            &buffer,
            buffer.version(),
            vec![Chip {
                offset: 4,
                len: 56,
                label: "main.rs:3".into(),
                look: ChipLook {
                    icon: SharedString::default(),
                    tint: hsla(0.0, 0.0, 0.0, 1.0),
                    tone: ChipTone::Normal,
                    tip: SharedString::default(),
                },
            }],
        );
        let hints = inlays.line(buffer.rope(), 0);
        let cuts = |hints: &[LineHint]| breaks(text.chars(), 4, 40, hints).len();
        assert!(cuts(&[]) > 0, "the words as written are long");
        assert_eq!(cuts(&hints), 0, "the chip is 12 columns");
        // The columns of the source still count, for moving by rows.
        let wrapped = breaks(text.chars(), 4, 24, &hints);
        assert!(wrapped.iter().all(|at| at.column >= 60), "{wrapped:?}");
    }
}
