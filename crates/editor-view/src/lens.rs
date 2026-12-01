//! Code lenses: clickable text above the line of a declaration, such as the number of places
//! that use it or a button that runs it.
//!
//! A lens is a block row above its line, so it is drawn small and muted in a row of its own,
//! lined up with the code, and the text below it does not move when it appears. The view draws
//! what it is given and reports the click; what the lenses say and what a click does belongs to
//! the window around it. Lenses follow the text through edits and stay on their lines until they
//! are set again.

use vireo_ui::gpui::Context;

use crate::blocks::{Block, BlockRow, BlockSegment, BlockSide, BlockTone, Owner};
use crate::view::EditorView;

/// The most lenses one line shows; the rest is cut.
const MAX_PER_LINE: usize = 6;

/// What stands between two lenses.
const SEPARATOR: &str = "  \u{b7}  ";

/// What a line says in lenses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeLens {
    /// The line, from zero, in the text of the version the lenses were set for.
    pub line: usize,
    /// The text of each lens, left to right.
    pub titles: Vec<String>,
}

/// The block row above the line of `lens`, which reports its `id` and the position of the title
/// that was clicked; `None` when no title says anything.
fn block_of(id: usize, lens: &CodeLens) -> Option<Block> {
    let mut segments = Vec::new();
    for (item, title) in lens.titles.iter().enumerate().take(MAX_PER_LINE) {
        let title = title.trim();
        if title.is_empty() {
            continue;
        }
        if !segments.is_empty() {
            segments.push(BlockSegment::text(SEPARATOR, BlockTone::Faint));
        }
        segments.push(BlockSegment::link(title.to_owned(), item));
    }
    (!segments.is_empty()).then(|| {
        Block::text(
            id,
            lens.line,
            BlockSide::Above,
            vec![BlockRow {
                segments,
                indented: true,
            }],
        )
    })
}

impl EditorView {
    /// Shows `lenses`, given for buffer `version`, in place of what was shown.
    pub fn set_code_lenses(&mut self, version: u64, lenses: &[CodeLens], cx: &mut Context<Self>) {
        let mut blocks: Vec<Block> = lenses
            .iter()
            .enumerate()
            .filter_map(|(id, lens)| block_of(id, lens))
            .collect();
        blocks.sort_by_key(|block| block.line);
        if self.put_blocks(Owner::Lens, version, blocks) {
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lens(line: usize, titles: &[&str]) -> CodeLens {
        CodeLens {
            line,
            titles: titles.iter().map(|title| (*title).to_owned()).collect(),
        }
    }

    #[test]
    fn titles_are_links_with_a_dot_between_them() {
        let block = block_of(3, &lens(7, &["2 uses", "Run"])).expect("a block");
        assert_eq!((block.id, block.line, block.side), (3, 7, BlockSide::Above));
        let row = &block.rows[0];
        assert!(row.indented);
        let shown: Vec<(&str, Option<usize>)> = row
            .segments
            .iter()
            .map(|segment| (segment.text.as_ref(), segment.action))
            .collect();
        assert_eq!(
            shown,
            [("2 uses", Some(0)), (SEPARATOR, None), ("Run", Some(1))]
        );
    }

    #[test]
    fn a_blank_title_keeps_the_place_of_the_others() {
        let block = block_of(0, &lens(0, &["", "Run", "  "])).expect("a block");
        let actions: Vec<Option<usize>> = block.rows[0]
            .segments
            .iter()
            .map(|segment| segment.action)
            .collect();
        assert_eq!(actions, [Some(1)]);
        assert!(block_of(0, &lens(0, &["", " "])).is_none());
    }

    #[test]
    fn a_line_shows_no_more_than_six_titles() {
        let titles: Vec<String> = (0..10).map(|n| format!("t{n}")).collect();
        let lens = CodeLens { line: 0, titles };
        let block = block_of(0, &lens).expect("a block");
        let links = block.rows[0]
            .segments
            .iter()
            .filter(|segment| segment.action.is_some())
            .count();
        assert_eq!(links, MAX_PER_LINE);
    }
}
