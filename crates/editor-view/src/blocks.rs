//! Block rows: whole rows between the lines of the text that hold something other than text, such
//! as the code lenses above a declaration, the lines of a suggestion below the cursor or a note
//! an extension leaves under a line.
//!
//! A block belongs to a line and sits above or below it. It takes rows of the view's grid, so
//! scrolling, folding, wrapping, the minimap and the pinned headers all count them, but it is no
//! part of the text: the cursor never lands in one, and the line numbers skip it. A block on a
//! line that is folded away is not shown. Blocks follow the text through edits like the marks of
//! the other decorations do and stay on their lines until their owner sets them again.
//!
//! Without blocks the view stores and computes nothing for them.

use std::collections::HashMap;
use std::sync::Arc;

use vireo_editor_core::Buffer;
use vireo_ui::gpui::{AnyView, EntityId, FocusHandle, SharedString};

use crate::edit_map::moves_lines;
use crate::runs::map_line;

/// The most rows one block of text takes; the rest is cut.
pub const MAX_BLOCK_ROWS: usize = 64;

/// The most rows a widget takes, however tall its view is.
pub const MAX_WIDGET_ROWS: usize = 160;

/// Which side of its line a block sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockSide {
    /// Between the line above and this one.
    Above,
    /// Between this line and the one below.
    Below,
}

/// How a piece of text in a block is colored; the theme gives the colors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlockTone {
    /// Secondary text, low contrast.
    #[default]
    Muted,
    /// What stands between pieces of text: fainter than muted.
    Faint,
    /// The accent color.
    Accent,
    /// Neutral information.
    Info,
    /// Something went right.
    Success,
    /// Something deserves a look.
    Warning,
    /// Something is wrong.
    Error,
    /// The faint code of a suggestion.
    Suggestion,
}

/// A piece of text in a row of a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockSegment {
    /// What is written.
    pub text: SharedString,
    /// How it is colored.
    pub tone: BlockTone,
    /// What a click on it is called when the owner is told, or `None` when it is not clickable.
    pub action: Option<usize>,
}

impl BlockSegment {
    /// Text that is only read.
    pub fn text(text: impl Into<SharedString>, tone: BlockTone) -> Self {
        Self {
            text: text.into(),
            tone,
            action: None,
        }
    }

    /// Text a click on which is reported as `action`.
    pub fn link(text: impl Into<SharedString>, action: usize) -> Self {
        Self {
            text: text.into(),
            tone: BlockTone::Muted,
            action: Some(action),
        }
    }
}

/// One row of a block: pieces of text from left to right.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlockRow {
    /// The pieces; none leaves the row empty.
    pub segments: Vec<BlockSegment>,
    /// Whether the row starts at the first character of the line it belongs to rather than at the
    /// left edge of the text.
    pub indented: bool,
}

/// Rows between lines, given by an owner.
///
/// A block holds rows of text, or a widget: a view the owner draws in the rows. A widget takes as
/// many rows as the view is tall once the editor has measured it, and the number of `rows` until
/// then; their content is of no matter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// What the owner calls it, handed back when something in it is clicked.
    pub id: usize,
    /// The line it belongs to, from zero, in the text of the version it was set for.
    pub line: usize,
    /// Above the line or below it.
    pub side: BlockSide,
    /// Its rows, top to bottom.
    pub rows: Vec<BlockRow>,
    /// The view drawn in the rows in place of text.
    pub widget: Option<AnyView>,
    /// The focus of the widget, which Tab in the text on its line moves into, and the stop
    /// after its last control, where Tab ends up when it has none to move to.
    pub focus: Option<(FocusHandle, FocusHandle)>,
}

impl Block {
    /// A block of rows of text.
    pub fn text(id: usize, line: usize, side: BlockSide, rows: Vec<BlockRow>) -> Self {
        Self {
            id,
            line,
            side,
            rows,
            widget: None,
            focus: None,
        }
    }

    /// A block that shows `view`, which takes `rows` rows until it has been measured.
    pub fn widget(id: usize, line: usize, side: BlockSide, view: AnyView, rows: usize) -> Self {
        Self {
            rows: vec![BlockRow::default(); rows.max(1)],
            widget: Some(view),
            ..Self::text(id, line, side, Vec::new())
        }
    }

    /// Lets Tab in the text of its line move into the widget: `focus` holds the focus whenever
    /// something in the widget does, and `end` is the stop after its last control.
    #[must_use]
    pub fn focusable(mut self, focus: FocusHandle, end: FocusHandle) -> Self {
        self.focus = Some((focus, end));
        self
    }
}

/// Who gave a set of blocks; each owner has its own set, which it replaces as a whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    /// The code lenses above declarations.
    Lens,
    /// The lines of a suggestion after the first.
    Ghost,
    /// Another part of the program, such as an extension.
    Named(SharedString),
}

/// The rows blocks take on one line, for the row map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Count {
    pub line: usize,
    pub above: usize,
    pub below: usize,
}

/// A block on its line now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placed {
    line: usize,
    side: BlockSide,
    /// Index of the set that holds it.
    set: usize,
    /// Index of the block in that set.
    index: usize,
}

/// A block of the entry [`Blocks::on_line`] finds, with where it comes from.
#[derive(Clone, Copy)]
pub(crate) struct Found<'a> {
    pub block: &'a Block,
    /// Index of the owner's set, which tells hits apart between owners.
    pub set: usize,
    /// Index of the block in its set.
    pub index: usize,
}

/// The blocks of one owner, as they were set.
struct Set {
    owner: Owner,
    blocks: Arc<[Block]>,
}

/// What the view keeps about blocks, in step with the text.
#[derive(Default)]
pub(crate) struct Blocks {
    sets: Vec<Set>,
    /// Every block of every set, sorted by line, then side, then set and index; at the text of
    /// buffer `version`.
    placed: Vec<Placed>,
    version: u64,
    generation: u64,
    counts: Arc<[Count]>,
    /// The rows each widget turned out to need, by the id of its view.
    measured: HashMap<EntityId, usize>,
}

impl Blocks {
    /// Whether there is nothing to show.
    pub(crate) fn is_empty(&self) -> bool {
        self.placed.is_empty()
    }

    /// Changes whenever the rows blocks take change.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// The rows blocks take, for each line that has some, ascending.
    pub(crate) fn counts(&self) -> &Arc<[Count]> {
        &self.counts
    }

    /// The rows block `index` of set `set` takes: those of its text, or what its widget needs.
    pub(crate) fn rows_of(&self, set: usize, index: usize) -> usize {
        let Some(block) = self.sets.get(set).and_then(|set| set.blocks.get(index)) else {
            return 0;
        };
        block
            .widget
            .as_ref()
            .and_then(|view| self.measured.get(&view.entity_id()))
            .map_or(block.rows.len(), |rows| *rows)
    }

    /// Notes that the widget of `view` needs `rows` rows. Whether the rows blocks take changed.
    pub(crate) fn set_measured(&mut self, view: EntityId, rows: usize) -> bool {
        let rows = rows.clamp(1, MAX_WIDGET_ROWS);
        let kept = self
            .sets
            .iter()
            .flat_map(|set| set.blocks.iter())
            .any(|block| {
                block
                    .widget
                    .as_ref()
                    .is_some_and(|widget| widget.entity_id() == view)
            });
        if !kept || self.measured.insert(view, rows) == Some(rows) {
            return false;
        }
        self.rebuild();
        true
    }

    /// What the owner calls block `index` of set `set`.
    pub(crate) fn id_of(&self, set: usize, index: usize) -> Option<usize> {
        Some(self.sets.get(set)?.blocks.get(index)?.id)
    }

    /// The owner of set `set`.
    pub(crate) fn owner(&self, set: usize) -> Option<&Owner> {
        self.sets.get(set).map(|set| &set.owner)
    }

    /// The blocks on line `line`, above first, in the order they were given.
    pub(crate) fn on_line(&self, line: usize) -> impl Iterator<Item = (BlockSide, Found<'_>)> {
        let from = self.placed.partition_point(|placed| placed.line < line);
        self.placed[from..]
            .iter()
            .take_while(move |placed| placed.line == line)
            .filter_map(|placed| {
                let block = self.sets.get(placed.set)?.blocks.get(placed.index)?;
                Some((
                    placed.side,
                    Found {
                        block,
                        set: placed.set,
                        index: placed.index,
                    },
                ))
            })
    }

    /// Brings the blocks to `buffer`: they stay on their lines through edits, those on lines an
    /// edit rewrote are gone, and a suggestion does not outlive any edit.
    pub(crate) fn sync(&mut self, buffer: &Buffer) {
        let version = buffer.version();
        if self.version == version {
            return;
        }
        let before = std::mem::replace(&mut self.version, version);
        if self.placed.is_empty() {
            return;
        }
        let ghost = self.set_of(&Owner::Ghost);
        let count = self.placed.len();
        self.placed.retain(|placed| Some(placed.set) != ghost);
        let mut moved = false;
        match buffer.changes_since(before) {
            // The history is gone, so nothing says where the lines went.
            None => self.placed.clear(),
            Some(changes) if changes.iter().any(moves_lines) => {
                moved = true;
                self.placed.retain_mut(|placed| {
                    map_line(placed.line, &changes).is_some_and(|line| {
                        placed.line = line;
                        true
                    })
                });
            }
            Some(_) => {}
        }
        if moved || self.placed.len() != count {
            self.rebuild();
        }
    }

    fn set_of(&self, owner: &Owner) -> Option<usize> {
        self.sets.iter().position(|set| set.owner == *owner)
    }

    /// Replaces the blocks of `owner` by `blocks`, whose lines are of the text at buffer version
    /// `version`. Blocks without rows are left out and the rows of one block are cut at
    /// [`MAX_BLOCK_ROWS`]. Whether anything changed.
    pub(crate) fn set(
        &mut self,
        buffer: &Buffer,
        owner: Owner,
        version: u64,
        mut blocks: Vec<Block>,
    ) -> bool {
        self.sync(buffer);
        blocks.retain(|block| !block.rows.is_empty());
        for block in &mut blocks {
            let most = if block.widget.is_some() {
                MAX_WIDGET_ROWS
            } else {
                MAX_BLOCK_ROWS
            };
            block.rows.truncate(most);
        }
        let at = if let Some(at) = self.set_of(&owner) {
            at
        } else if blocks.is_empty() {
            return false;
        } else {
            self.sets.push(Set {
                owner,
                blocks: Arc::from([]),
            });
            self.sets.len() - 1
        };
        // The lines were given for `version`; the text may have moved on since.
        let changes = (version != self.version)
            .then(|| buffer.changes_since(version))
            .map(Option::unwrap_or_default);
        let lines: Vec<Option<usize>> = blocks
            .iter()
            .map(|block| match &changes {
                Some(changes) => map_line(block.line, changes),
                None => Some(block.line),
            })
            .collect();
        let unchanged = *self.sets[at].blocks == blocks[..]
            && self
                .placed
                .iter()
                .filter(|placed| placed.set == at)
                .map(|placed| placed.line)
                .eq(lines.iter().copied().flatten());
        if unchanged {
            return false;
        }
        self.placed.retain(|placed| placed.set != at);
        for (index, (block, line)) in blocks.iter().zip(&lines).enumerate() {
            if let Some(line) = line {
                self.placed.push(Placed {
                    line: *line,
                    side: block.side,
                    set: at,
                    index,
                });
            }
        }
        self.sets[at].blocks = blocks.into();
        self.forget_unused_measures();
        self.rebuild();
        true
    }

    /// Drops what was measured of widgets that no block shows any more.
    fn forget_unused_measures(&mut self) {
        if self.measured.is_empty() {
            return;
        }
        let shown: std::collections::HashSet<EntityId> = self
            .sets
            .iter()
            .flat_map(|set| set.blocks.iter())
            .filter_map(|block| block.widget.as_ref().map(AnyView::entity_id))
            .collect();
        self.measured.retain(|view, _| shown.contains(view));
    }

    /// Sorts what is placed and counts the rows each line takes.
    fn rebuild(&mut self) {
        self.placed
            .sort_by_key(|placed| (placed.line, placed.side, placed.set, placed.index));
        let mut counts: Vec<Count> = Vec::new();
        for placed in &self.placed {
            let rows = self.rows_of(placed.set, placed.index);
            if counts.last().is_none_or(|last| last.line != placed.line) {
                counts.push(Count {
                    line: placed.line,
                    above: 0,
                    below: 0,
                });
            }
            let last = counts.last_mut().expect("a count was pushed");
            match placed.side {
                BlockSide::Above => last.above += rows,
                BlockSide::Below => last.below += rows,
            }
        }
        self.counts = counts.into();
        self.generation += 1;
    }
}

#[cfg(test)]
mod tests {
    use vireo_editor_core::Edit;

    use super::*;

    fn block(id: usize, line: usize, side: BlockSide, rows: usize) -> Block {
        Block::text(id, line, side, vec![BlockRow::default(); rows])
    }

    fn named(name: &'static str) -> Owner {
        Owner::Named(name.into())
    }

    fn counts(blocks: &Blocks) -> Vec<(usize, usize, usize)> {
        blocks
            .counts()
            .iter()
            .map(|count| (count.line, count.above, count.below))
            .collect()
    }

    #[test]
    fn counts_add_up_the_rows_above_and_below_each_line() {
        let buffer = Buffer::new("a\nb\nc\nd\n");
        let mut blocks = Blocks::default();
        assert!(blocks.is_empty());
        blocks.set(
            &buffer,
            Owner::Lens,
            buffer.version(),
            vec![
                block(0, 1, BlockSide::Above, 1),
                block(1, 3, BlockSide::Above, 2),
            ],
        );
        blocks.set(
            &buffer,
            Owner::Ghost,
            buffer.version(),
            vec![block(0, 1, BlockSide::Below, 3)],
        );
        blocks.set(
            &buffer,
            named("notes"),
            buffer.version(),
            vec![block(7, 1, BlockSide::Above, 2)],
        );
        assert_eq!(counts(&blocks), [(1, 3, 3), (3, 2, 0)]);
        let found: Vec<(BlockSide, usize, usize)> = blocks
            .on_line(1)
            .map(|(side, found)| (side, found.set, found.block.id))
            .collect();
        assert_eq!(
            found,
            [
                (BlockSide::Above, 0, 0),
                (BlockSide::Above, 2, 7),
                (BlockSide::Below, 1, 0)
            ]
        );
        assert_eq!(blocks.on_line(2).count(), 0);
    }

    #[test]
    fn an_owner_replaces_only_its_own_blocks() {
        let buffer = Buffer::new("a\nb\nc\n");
        let mut blocks = Blocks::default();
        let version = buffer.version();
        blocks.set(
            &buffer,
            Owner::Lens,
            version,
            vec![block(0, 0, BlockSide::Above, 1)],
        );
        blocks.set(
            &buffer,
            named("x"),
            version,
            vec![block(0, 2, BlockSide::Below, 1)],
        );
        let generation = blocks.generation();
        // The same blocks again change nothing.
        assert!(!blocks.set(
            &buffer,
            Owner::Lens,
            version,
            vec![block(0, 0, BlockSide::Above, 1)]
        ));
        assert_eq!(blocks.generation(), generation);
        assert!(blocks.set(&buffer, Owner::Lens, version, Vec::new()));
        assert_eq!(counts(&blocks), [(2, 0, 1)]);
        assert!(!blocks.set(&buffer, named("never"), version, Vec::new()));
    }

    #[test]
    fn blocks_without_rows_are_left_out_and_tall_ones_cut() {
        let buffer = Buffer::new("a\n");
        let mut blocks = Blocks::default();
        blocks.set(
            &buffer,
            Owner::Lens,
            buffer.version(),
            vec![
                block(0, 0, BlockSide::Above, 0),
                block(1, 0, BlockSide::Below, MAX_BLOCK_ROWS + 10),
            ],
        );
        assert_eq!(counts(&blocks), [(0, 0, MAX_BLOCK_ROWS)]);
    }

    #[test]
    fn blocks_follow_the_lines_through_edits() {
        let mut buffer = Buffer::new("a\nb\nc\n");
        let mut blocks = Blocks::default();
        blocks.set(
            &buffer,
            Owner::Lens,
            buffer.version(),
            vec![
                block(0, 1, BlockSide::Above, 1),
                block(1, 2, BlockSide::Above, 1),
            ],
        );
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "new\n".to_owned(),
            }])
            .expect("an edit that fits");
        blocks.sync(&buffer);
        assert_eq!(counts(&blocks), [(2, 1, 0), (3, 1, 0)]);
    }

    #[test]
    fn typing_inside_a_line_leaves_the_counts_alone() {
        let mut buffer = Buffer::new("a\nb\n");
        let mut blocks = Blocks::default();
        blocks.set(
            &buffer,
            Owner::Lens,
            buffer.version(),
            vec![block(0, 1, BlockSide::Above, 1)],
        );
        let generation = blocks.generation();
        buffer
            .edit(vec![Edit {
                range: 2..2,
                text: "xyz".to_owned(),
            }])
            .expect("an edit that fits");
        blocks.sync(&buffer);
        assert_eq!(blocks.generation(), generation);
        assert_eq!(counts(&blocks), [(1, 1, 0)]);
    }

    #[test]
    fn a_block_on_a_rewritten_line_is_gone() {
        let mut buffer = Buffer::new("a\nb\nc\n");
        let mut blocks = Blocks::default();
        blocks.set(
            &buffer,
            Owner::Lens,
            buffer.version(),
            vec![
                block(0, 1, BlockSide::Above, 1),
                block(1, 2, BlockSide::Above, 1),
            ],
        );
        buffer
            .edit(vec![Edit {
                range: 0..3,
                text: "x".to_owned(),
            }])
            .expect("an edit that fits");
        blocks.sync(&buffer);
        assert_eq!(counts(&blocks), [(1, 1, 0)]);
    }

    #[test]
    fn a_suggestion_does_not_outlive_an_edit() {
        let mut buffer = Buffer::new("a\nb\n");
        let mut blocks = Blocks::default();
        let version = buffer.version();
        blocks.set(
            &buffer,
            Owner::Ghost,
            version,
            vec![block(0, 0, BlockSide::Below, 2)],
        );
        blocks.set(
            &buffer,
            Owner::Lens,
            version,
            vec![block(0, 1, BlockSide::Above, 1)],
        );
        buffer
            .edit(vec![Edit {
                range: 1..1,
                text: "x".to_owned(),
            }])
            .expect("an edit that fits");
        blocks.sync(&buffer);
        assert_eq!(counts(&blocks), [(1, 1, 0)]);
    }

    #[test]
    fn lines_given_for_an_older_text_are_moved_to_the_text_now() {
        let mut buffer = Buffer::new("a\nb\n");
        let before = buffer.version();
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "x\n".to_owned(),
            }])
            .expect("an edit that fits");
        let mut blocks = Blocks::default();
        blocks.set(
            &buffer,
            Owner::Lens,
            before,
            vec![block(0, 1, BlockSide::Above, 1)],
        );
        assert_eq!(counts(&blocks), [(2, 1, 0)]);
    }

    #[test]
    fn nothing_is_kept_without_blocks() {
        let mut buffer = Buffer::new("a\nb\n");
        let mut blocks = Blocks::default();
        buffer
            .edit(vec![Edit {
                range: 0..0,
                text: "x\n".to_owned(),
            }])
            .expect("an edit that fits");
        blocks.sync(&buffer);
        assert!(blocks.is_empty() && blocks.counts().is_empty());
        assert_eq!(blocks.generation(), 0);
    }
}
