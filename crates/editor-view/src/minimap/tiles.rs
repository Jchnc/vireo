//! What the minimap draws for each line, kept in tiles of lines.
//!
//! A line becomes a handful of [`Block`]s, one for each stretch of one color between spaces.
//! The blocks know nothing of the theme (a color is the index of a highlight class) or of the
//! scale, so only edits, a new syntax tree, other hints or another wrap throw them away. A tile
//! holds [`TILE_LINES`] lines; an edit inside a line empties that line's place in its tile, and
//! one that moves lines drops the tiles from there on. Lines are drawn when they first come
//! into view, so what an edit costs depends on what is on screen, not on the size of the file.

use std::collections::HashMap;
use std::rc::Rc;

use unicode_width::UnicodeWidthChar as _;
use vireo_editor_core::Buffer;
use vireo_language::{Highlight, HighlightSpan};

use super::COLUMNS;
use crate::edit_map::moves_lines;
use crate::geometry::MAX_SHAPED_BYTES;
use crate::inlays::{Inlays, LineHint};
use crate::rows::Visible;
use crate::syntax::{SyntaxState, highlight_batches};
use crate::wrap::breaks;

/// Lines in a tile.
pub(crate) const TILE_LINES: usize = 64;
/// Tiles kept; more than a screenful of the minimap needs, so only scrolling far away throws
/// them out.
const MAX_TILES: usize = 256;

/// The color index of text no highlight covers.
pub(crate) const PLAIN: u8 = 13;
const _: () = assert!(Highlight::ALL.len() == PLAIN as usize);

/// A run of one color on one row of a line, in columns of that row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    /// Which row of the line, when it wraps.
    pub row: u16,
    /// First column on the row.
    pub start: u32,
    /// Columns it covers.
    pub len: u32,
    /// The highlight class, or [`PLAIN`].
    pub color: u8,
}

/// What decides how a line comes out, besides its text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub tab_width: usize,
    /// Columns rows wrap at, when wrapping.
    pub wrap_columns: Option<usize>,
    /// Generation of the syntax tree the colors came from.
    pub syntax: u64,
    /// Generation of the inlay hints, which move where rows break.
    pub hints: u64,
}

/// The blocks of one line; empty for a line of spaces.
pub(crate) type LineBlocks = Rc<[Block]>;

struct Tile {
    lines: Vec<Option<LineBlocks>>,
}

impl Tile {
    fn new() -> Self {
        Self {
            lines: vec![None; TILE_LINES],
        }
    }
}

/// The blocks of the lines drawn so far.
#[derive(Default)]
pub(crate) struct Tiles {
    shape: Shape,
    version: u64,
    chunks: HashMap<usize, Tile>,
}

impl Tiles {
    /// Brings the tiles up to `buffer` seen with `shape`: whatever an edit since the last call
    /// changed is dropped, and everything is when `shape` differs or the edits are not known.
    pub(crate) fn validate(&mut self, buffer: &Buffer, shape: Shape) {
        let version = buffer.version();
        if self.shape != shape {
            self.chunks.clear();
        } else if self.version != version {
            match buffer.changes_since(self.version) {
                Some(changes) => {
                    for change in &changes {
                        self.invalidate(change.start_point.row, moves_lines(change));
                    }
                }
                None => self.chunks.clear(),
            }
        }
        self.shape = shape;
        self.version = version;
    }

    /// Forgets line `line`, and every line after it when `moved` because lines were added or
    /// removed there.
    fn invalidate(&mut self, line: usize, moved: bool) {
        let (chunk, at) = (line / TILE_LINES, line % TILE_LINES);
        if moved {
            self.chunks.retain(|index, _| *index <= chunk);
            if let Some(tile) = self.chunks.get_mut(&chunk) {
                tile.lines[at..].fill(None);
            }
        } else if let Some(tile) = self.chunks.get_mut(&chunk) {
            tile.lines[at] = None;
        }
    }

    /// The blocks of `line`, when they have been made.
    pub(crate) fn get(&self, line: usize) -> Option<&LineBlocks> {
        self.chunks
            .get(&(line / TILE_LINES))?
            .lines
            .get(line % TILE_LINES)?
            .as_ref()
    }

    fn insert(&mut self, line: usize, blocks: LineBlocks) {
        let tile = self
            .chunks
            .entry(line / TILE_LINES)
            .or_insert_with(Tile::new);
        tile.lines[line % TILE_LINES] = Some(blocks);
    }

    /// Makes the blocks of the `lines`, ascending, that are not there yet. Lines next to each
    /// other share one query for their highlights.
    pub(crate) fn fill(&mut self, lines: &[usize], source: &Source<'_>) {
        if self.chunks.len() > MAX_TILES {
            self.chunks.clear();
        }
        let line_count = source.buffer.line_count();
        let missing: Vec<usize> = lines
            .iter()
            .copied()
            .filter(|line| *line < line_count && self.get(*line).is_none())
            .collect();
        let rope = source.buffer.rope();
        let batches = Visible::new(missing)
            .stretches()
            .into_iter()
            .flat_map(|stretch| {
                highlight_batches(rope, stretch.start..stretch.end.min(rope.len_lines()))
            });
        for (lines, bytes) in batches {
            let spans = source.syntax.highlights(source.buffer, bytes);
            for line in lines {
                let first = spans.partition_point(|span| span.range.end <= rope.line_to_byte(line));
                let hints = if self.shape.wrap_columns.is_some() {
                    source.inlays.line(rope, line)
                } else {
                    Vec::new()
                };
                let chars: Vec<char> = source
                    .buffer
                    .line(line)
                    .chars()
                    .take(MAX_SHAPED_BYTES)
                    .collect();
                let blocks = line_blocks(
                    &chars,
                    rope.line_to_byte(line),
                    &spans[first..],
                    &hints,
                    self.shape,
                );
                self.insert(line, blocks.into());
            }
        }
    }
}

/// Where the lines come from.
pub(crate) struct Source<'a> {
    pub buffer: &'a Buffer,
    pub syntax: &'a SyntaxState,
    pub inlays: &'a Inlays,
}

/// The blocks of a line made of `chars`, which starts at byte `base` of the text. `spans` are
/// the highlights from the one that reaches the line on; `hints` are the line's inlay hints,
/// which only matter for where its rows break.
pub(crate) fn line_blocks(
    chars: &[char],
    base: usize,
    spans: &[HighlightSpan],
    hints: &[LineHint],
    shape: Shape,
) -> Vec<Block> {
    let tab_width = shape.tab_width.max(1);
    let text = chars
        .iter()
        .copied()
        .take_while(|ch| *ch != '\n' && *ch != '\r');
    let row_starts: Vec<usize> = shape.wrap_columns.map_or_else(Vec::new, |columns| {
        breaks(text.clone(), tab_width, columns, hints)
            .iter()
            .map(|at| at.column)
            .collect()
    });
    let mut out: Vec<Block> = Vec::new();
    let (mut column, mut byte, mut span) = (0, base, 0);
    let (mut row, mut row_start) = (0_usize, 0_usize);
    // Whether the last block can still grow, which spaces and row ends stop.
    let mut open = false;
    for ch in text {
        while row_starts.get(row).is_some_and(|start| *start <= column) {
            row_start = row_starts[row];
            row += 1;
            open = false;
        }
        let width = if ch == '\t' {
            tab_width - column % tab_width
        } else {
            ch.width().unwrap_or(0)
        };
        if shape.wrap_columns.is_none() && column >= COLUMNS {
            break;
        }
        if ch.is_whitespace() {
            open = false;
        } else {
            while spans.get(span).is_some_and(|found| found.range.end <= byte) {
                span += 1;
            }
            let color = spans
                .get(span)
                .filter(|found| found.range.start <= byte)
                .map_or(PLAIN, |found| class_index(found.highlight));
            let at = u32::try_from(column - row_start).unwrap_or(u32::MAX);
            let len = u32::try_from(width).unwrap_or(1);
            match out.last_mut() {
                Some(last) if open && last.color == color => last.len += len,
                _ => {
                    out.push(Block {
                        row: u16::try_from(row).unwrap_or(u16::MAX),
                        start: at,
                        len,
                        color,
                    });
                    open = true;
                }
            }
        }
        column += width;
        byte += ch.len_utf8();
    }
    out
}

/// The index of a highlight class among all of them.
fn class_index(highlight: Highlight) -> u8 {
    Highlight::ALL
        .iter()
        .position(|class| *class == highlight)
        .and_then(|at| u8::try_from(at).ok())
        .unwrap_or(PLAIN)
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Edit;

    use super::*;

    const SHAPE: Shape = Shape {
        tab_width: 4,
        wrap_columns: None,
        syntax: 0,
        hints: 0,
    };

    fn blocks(text: &str, spans: &[HighlightSpan], shape: Shape) -> Vec<Block> {
        let chars: Vec<char> = text.chars().collect();
        line_blocks(&chars, 0, spans, &[], shape)
    }

    fn span(range: std::ops::Range<usize>, highlight: Highlight) -> HighlightSpan {
        HighlightSpan { range, highlight }
    }

    fn at(start: u32, len: u32, color: u8) -> Block {
        Block {
            row: 0,
            start,
            len,
            color,
        }
    }

    #[test]
    fn words_are_blocks_and_spaces_are_gaps() {
        assert_eq!(
            blocks("let  x = 1;", &[], SHAPE),
            [
                at(0, 3, PLAIN),
                at(5, 1, PLAIN),
                at(7, 1, PLAIN),
                at(9, 2, PLAIN)
            ]
        );
        assert_eq!(blocks("   \t ", &[], SHAPE).len(), 0);
        assert_eq!(blocks("", &[], SHAPE).len(), 0);
    }

    #[test]
    fn tabs_and_wide_characters_take_the_columns_they_show_in() {
        // The tab reaches column 4; the wide character takes two columns.
        assert_eq!(blocks("\tab\u{4e2d}c", &[], SHAPE), [at(4, 5, PLAIN)]);
        assert_eq!(
            blocks("a\tb", &[], SHAPE),
            [at(0, 1, PLAIN), at(4, 1, PLAIN)]
        );
    }

    #[test]
    fn highlights_set_the_colors_and_split_words() {
        // "fn" is a keyword, "main" a function, in a line that starts at byte 10.
        let spans = [
            span(10..12, Highlight::Keyword),
            span(13..17, Highlight::Function),
        ];
        let chars: Vec<char> = "fn main()".chars().collect();
        let made = line_blocks(&chars, 10, &spans, &[], SHAPE);
        assert_eq!(
            made,
            [at(0, 2, 0), at(3, 4, 3), at(7, 2, PLAIN)],
            "keyword, function, the rest plain"
        );
        // A word whose highlight changes in the middle becomes two blocks.
        let split = blocks("ab", &[span(0..1, Highlight::Type)], SHAPE);
        assert_eq!(split, [at(0, 1, 4), at(1, 1, PLAIN)]);
    }

    #[test]
    fn a_line_is_cut_after_the_columns_drawn() {
        let long = "x".repeat(COLUMNS * 3);
        let made = blocks(&long, &[], SHAPE);
        assert_eq!(made.len(), 1);
        assert_eq!(made[0].start + made[0].len, u32::try_from(COLUMNS).unwrap());
    }

    #[test]
    fn a_wrapped_line_goes_on_in_rows_that_start_at_their_own_column() {
        let shape = Shape {
            wrap_columns: Some(10),
            ..SHAPE
        };
        let made = blocks("aaaa bbbb cccc dddd", &[], shape);
        let rows: Vec<(u16, u32, u32)> = made
            .iter()
            .map(|block| (block.row, block.start, block.len))
            .collect();
        assert_eq!(rows, [(0, 0, 4), (0, 5, 4), (1, 0, 4), (1, 5, 4)]);
        // Wrapping draws what nothing else cut off.
        assert_eq!(blocks(&"y".repeat(35), &[], shape).len(), 4);
    }

    fn buffer(lines: usize) -> Buffer {
        Buffer::new(&"word\n".repeat(lines))
    }

    fn filled(buffer: &Buffer, lines: usize) -> Tiles {
        let mut tiles = Tiles::default();
        tiles.validate(buffer, SHAPE);
        for line in 0..lines {
            tiles.insert(line, Rc::from(vec![at(0, 4, PLAIN)]));
        }
        tiles
    }

    fn present(tiles: &Tiles, lines: usize) -> Vec<usize> {
        (0..lines)
            .filter(|line| tiles.get(*line).is_some())
            .collect()
    }

    fn edit(buffer: &mut Buffer, at: usize, text: &str) {
        buffer
            .edit([Edit {
                range: at..at,
                text: text.to_owned(),
            }])
            .expect("a valid edit");
    }

    #[test]
    fn an_edit_inside_a_line_drops_only_that_line() {
        let mut buffer = buffer(300);
        let mut tiles = filled(&buffer, 300);
        // Line 70 starts at byte 350.
        edit(&mut buffer, 350, "x");
        tiles.validate(&buffer, SHAPE);
        let kept = present(&tiles, 300);
        assert_eq!(kept.len(), 299);
        assert!(!kept.contains(&70));
    }

    #[test]
    fn a_line_break_drops_the_line_and_what_follows_it() {
        let mut buffer = buffer(300);
        let mut tiles = filled(&buffer, 300);
        edit(&mut buffer, 350, "\n");
        tiles.validate(&buffer, SHAPE);
        // Everything before line 70 stays, including the rest of its tile.
        assert_eq!(present(&tiles, 300), (0..70).collect::<Vec<_>>());
    }

    #[test]
    fn a_new_shape_or_unknown_edits_drop_everything() {
        let buffer = buffer(100);
        let mut tiles = filled(&buffer, 100);
        tiles.validate(&buffer, Shape { syntax: 1, ..SHAPE });
        assert_eq!(present(&tiles, 100).len(), 0);

        let mut tiles = filled(&buffer, 100);
        // A buffer whose history does not reach back to the tiles' version.
        let other = Buffer::new("other\n");
        tiles.version = other.version() + 100;
        tiles.validate(&other, SHAPE);
        assert_eq!(present(&tiles, 100).len(), 0);
    }

    #[test]
    fn an_untouched_buffer_keeps_every_tile() {
        let buffer = buffer(200);
        let mut tiles = filled(&buffer, 200);
        tiles.validate(&buffer, SHAPE);
        assert_eq!(present(&tiles, 200).len(), 200);
    }

    #[test]
    fn filling_makes_missing_lines_and_leaves_the_rest() {
        let buffer = buffer(10);
        let syntax = SyntaxState::default();
        let inlays = Inlays::default();
        let source = Source {
            buffer: &buffer,
            syntax: &syntax,
            inlays: &inlays,
        };
        let mut tiles = Tiles::default();
        tiles.validate(&buffer, SHAPE);
        tiles.insert(2, Rc::from(Vec::new()));
        tiles.fill(&[1, 2, 3, 99], &source);
        assert_eq!(present(&tiles, 10), [1, 2, 3]);
        // The line that was there is as it was; the new ones are made.
        assert!(tiles.get(2).expect("kept").is_empty());
        assert_eq!(tiles.get(1).expect("made").as_ref(), [at(0, 4, PLAIN)]);
    }
}
