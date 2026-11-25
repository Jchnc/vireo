//! Where the blocks of a long document are, for drawing only those near the
//! view.
//!
//! Drawing every block of a document of thousands costs a frame most of a
//! second, and the preview is drawn again for every scroll. A long document
//! draws the blocks in and near the view, and stands a space of the height
//! of the others where they would be. How high a block is is known once it
//! has been drawn; until then it counts as the average of those that have.
//! When a block that was a guess turns out higher or lower than that, the
//! scroll moves with the blocks above the view so that what is in it stays
//! where it is.
//!
//! Everything here is arithmetic on heights in pixels, so it is tested
//! without a window.

use std::ops::Range;

/// A document has to be this long, in blocks, to draw only part of it. Fewer
/// are drawn whole, which a frame can afford and which keeps their text
/// selectable from end to end.
pub(super) const WINDOWED_FROM: usize = 150;

/// What a block counts as, in pixels, before any has been measured.
const FIRST_GUESS: f32 = 80.0;

#[derive(Default)]
pub(super) struct BlockLayout {
    /// How high each block was when it was drawn.
    measured: Vec<Option<f32>>,
    /// Their total, and how many there are, for the average.
    sum: f32,
    count: usize,
    /// The top of each block, and then the end of the last, from the top of
    /// the scrolled content, as of the last frame.
    tops: Vec<f32>,
    /// The blocks that were drawn in the last frame, and whether a space stood before them.
    drawn: Range<usize>,
    spaced: bool,
    /// What the heights were measured at.
    width: f32,
    zoom: f32,
}

/// Where the blocks that are drawn go, between two spaces that stand for the
/// ones that are not.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Window {
    pub blocks: Range<usize>,
    /// The height of the space before the first block, and after the last,
    /// without the gaps between children that the scrolled element adds.
    pub before: Option<f32>,
    pub after: Option<f32>,
}

impl BlockLayout {
    /// A document of another text: its blocks are not those that were
    /// measured, though most keep their height.
    pub(super) fn restart(&mut self, blocks: usize) {
        self.measured.resize(blocks, None);
        self.drawn = 0..0;
        self.spaced = false;
        self.tops.clear();
        self.recount();
    }

    /// Forgets the heights when the width or the zoom they were measured at
    /// changed, which wraps the text again.
    pub(super) fn measured_at(&mut self, width: f32, zoom: f32) {
        // A width that moved by a pixel is the scrollbar coming or going, not
        // a resize.
        if (self.width - width).abs() > 1.0 || (self.zoom - zoom).abs() > f32::EPSILON {
            self.measured.iter_mut().for_each(|height| *height = None);
            self.recount();
            self.width = width;
            self.zoom = zoom;
        }
    }

    fn recount(&mut self) {
        let heights = self.measured.iter().flatten();
        self.sum = heights.clone().sum();
        self.count = heights.count();
    }

    /// What a block that has not been measured counts as.
    fn guess(&self) -> f32 {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a document has far fewer blocks"
        )]
        let count = self.count as f32;
        if self.count == 0 {
            FIRST_GUESS * self.zoom.max(f32::EPSILON)
        } else {
            self.sum / count
        }
    }

    /// The top of block `index` from the top of the scrolled content, or the
    /// end of the document for the one past the last.
    pub(super) fn top_of(&self, index: usize) -> Option<f32> {
        self.tops.get(index).copied()
    }

    /// The last block that starts at or above `y`, if any does.
    pub(super) fn index_at(&self, y: f32) -> Option<usize> {
        let blocks = self.tops.len().saturating_sub(1);
        self.tops[..blocks]
            .partition_point(|top| *top <= y)
            .checked_sub(1)
    }

    /// Takes in the heights of blocks drawn in the last frame, and works out
    /// where every block is, `lead` below the top of the content with `gap`
    /// between blocks. Returns how far the block at `scroll_top` moved, which
    /// the scroll has to follow to keep it in place.
    pub(super) fn update(
        &mut self,
        heights: impl IntoIterator<Item = (usize, f32)>,
        (scroll_top, lead, gap): (f32, f32, f32),
    ) -> f32 {
        let anchor = self.index_at(scroll_top);
        let before = anchor.and_then(|index| self.top_of(index));
        for (index, height) in heights {
            if let Some(slot) = self.measured.get_mut(index) {
                *slot = Some(height);
            }
        }
        self.recount();
        let guess = self.guess();
        let mut tops = Vec::with_capacity(self.measured.len() + 1);
        let mut top = lead;
        for height in &self.measured {
            tops.push(top);
            top += height.unwrap_or(guess) + gap;
        }
        tops.push(top);
        self.tops = tops;
        match (anchor, before) {
            (Some(index), Some(before)) => self.top_of(index).map_or(0.0, |now| now - before),
            _ => 0.0,
        }
    }

    /// The blocks to draw for a view that starts `scroll_top` down and is
    /// `height` tall, with a view's worth more each side, and where the
    /// spaces for the others go. With the blocks not placed yet, as in the
    /// first frame, only the first ones are drawn.
    pub(super) fn window(&mut self, scroll_top: f32, height: f32, gap: f32, lead: f32) -> Window {
        let blocks = self.measured.len();
        let height = height.max(1.0);
        let (from, to) = (scroll_top - height, scroll_top + 2.0 * height);
        let first = self.index_at(from).unwrap_or(0);
        let end = self.tops[..blocks.min(self.tops.len())]
            .partition_point(|top| *top < to)
            .max(first + 1)
            .min(blocks);
        let first = first.min(end.saturating_sub(1));
        self.drawn = first..end;
        self.spaced = first > 0;
        let space = |from: usize, to: usize| {
            let start = self.tops.get(from).copied().unwrap_or(lead);
            let stop = self.tops.get(to).copied().unwrap_or(lead);
            (to > from).then_some(stop - start - gap)
        };
        Window {
            blocks: first..end,
            before: space(0, first),
            after: space(end, blocks),
        }
    }

    /// The blocks that were drawn in the last frame, each with its place
    /// among the children of the scrolled element, where its height is.
    pub(super) fn drawn(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let lead = usize::from(self.spaced);
        self.drawn
            .clone()
            .map(move |block| (block, block - self.drawn.start + lead))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAP: f32 = 10.0;
    const LEAD: f32 = 20.0;

    fn layout(blocks: usize) -> BlockLayout {
        let mut layout = BlockLayout::default();
        layout.measured_at(800.0, 1.0);
        layout.restart(blocks);
        layout
    }

    #[test]
    fn blocks_not_measured_count_as_the_first_guess() {
        let mut layout = layout(4);
        layout.update([], (0.0, LEAD, GAP));
        assert_eq!(layout.top_of(0), Some(LEAD));
        assert_eq!(layout.top_of(1), Some(LEAD + FIRST_GUESS + GAP));
        assert_eq!(layout.top_of(4), Some(LEAD + 4.0 * (FIRST_GUESS + GAP)));
        assert_eq!(layout.top_of(5), None);
    }

    #[test]
    fn blocks_not_measured_count_as_the_average_of_those_that_are() {
        let mut layout = layout(4);
        layout.update([(0, 10.0), (1, 30.0)], (0.0, LEAD, GAP));
        // The two blocks that are unknown are 20 high, as the two known are
        // on average.
        assert_eq!(layout.top_of(2), Some(LEAD + 10.0 + GAP + 30.0 + GAP));
        assert_eq!(
            layout.top_of(4),
            Some(LEAD + 10.0 + 30.0 + 20.0 + 20.0 + 4.0 * GAP)
        );
    }

    #[test]
    fn the_block_at_the_top_of_the_view_stays_where_it_is() {
        let mut layout = layout(10);
        layout.update((0..10).map(|index| (index, 100.0)), (0.0, LEAD, GAP));
        // The view starts in block 5.
        let view = layout.top_of(5).expect("placed") + 3.0;
        // Blocks 1 and 2, above the view, turn out 20 higher.
        let moved = layout.update([(1, 120.0), (2, 120.0)], (view, LEAD, GAP));
        assert!((moved - 40.0).abs() < 0.01, "{moved}");
        // Blocks that are in or below the view do not move it.
        let view = layout.top_of(5).expect("placed");
        let moved = layout.update([(5, 500.0), (6, 500.0)], (view, LEAD, GAP));
        assert!(moved.abs() < 0.01, "{moved}");
    }

    #[test]
    fn a_new_average_moves_the_guesses_above_the_view_too() {
        let mut layout = layout(10);
        layout.update([], (0.0, LEAD, GAP));
        let view = layout.top_of(8).expect("placed");
        // Block 9 is measured, and the average of what is known changes the
        // eight guesses above the view with it.
        let moved = layout.update([(9, 180.0)], (view, LEAD, GAP));
        assert!((moved - 8.0 * 100.0).abs() < 0.01, "{moved}");
    }

    #[test]
    fn the_window_holds_the_view_and_a_view_either_side() {
        let mut layout = layout(100);
        layout.update((0..100).map(|index| (index, 100.0)), (0.0, LEAD, GAP));
        // Blocks are 110 apart, from 20 on. The view is 300 tall at 5,000.
        let window = layout.window(5000.0, 300.0, GAP, LEAD);
        // 4,700 is in block 42 (4,640 to 4,740); 5,600 ends in block 50.
        assert_eq!(window.blocks, 42..51);
        // The first block is the second child, after the space.
        assert_eq!(layout.drawn().next(), Some((42, 1)));
        assert_eq!(layout.drawn().last(), Some((50, 9)));
        // The spaces stand for the 42 blocks before and the 49 after, less
        // the gap that the scrolled element puts beside each.
        assert_eq!(window.before, Some(42.0 * 110.0 - GAP));
        assert_eq!(window.after, Some(49.0 * 110.0 - GAP));
    }

    #[test]
    fn the_spaces_and_the_blocks_add_up_to_the_whole() {
        let mut layout = layout(60);
        layout.update(
            (0..60u16).map(|index| (usize::from(index), 40.0 + f32::from(index))),
            (0.0, LEAD, GAP),
        );
        for scroll_top in [0.0, 700.0, 1900.0, 100_000.0] {
            let window = layout.window(scroll_top, 400.0, GAP, LEAD);
            // The content as the scrolled element lays it out: the lead, a
            // child, and a gap before each of the others.
            let blocks: f32 = window
                .blocks
                .clone()
                .map(|index| {
                    layout.top_of(index + 1).expect("placed")
                        - layout.top_of(index).expect("placed")
                        - GAP
                })
                .sum();
            let children = usize::from(window.before.is_some())
                + window.blocks.len()
                + usize::from(window.after.is_some());
            let total = LEAD
                + window.before.unwrap_or(0.0)
                + blocks
                + window.after.unwrap_or(0.0)
                + f32::from(u16::try_from(children - 1).expect("a few children")) * GAP;
            let end = layout.top_of(60).expect("placed") - GAP;
            assert!(
                (total - end).abs() < 0.01,
                "{scroll_top}: {total} against {end}"
            );
        }
    }

    #[test]
    fn the_first_frame_draws_a_few_blocks() {
        let mut layout = layout(1000);
        layout.update([], (0.0, LEAD, GAP));
        let window = layout.window(0.0, 800.0, GAP, LEAD);
        assert_eq!(window.before, None);
        // Two views' worth of guesses of 80 and a gap.
        assert_eq!(window.blocks, 0..18);
        assert!(window.after.is_some());
    }

    #[test]
    fn a_document_that_ends_before_the_window_does_has_no_space_after() {
        let mut layout = layout(5);
        layout.update((0..5).map(|index| (index, 100.0)), (0.0, LEAD, GAP));
        let window = layout.window(0.0, 800.0, GAP, LEAD);
        assert_eq!(
            (window.blocks, window.before, window.after),
            (0..5, None, None)
        );
        // Scrolled far past the end, the last block is still drawn.
        let window = layout.window(10_000.0, 800.0, GAP, LEAD);
        assert_eq!(window.blocks, 4..5);
    }

    #[test]
    fn the_block_at_a_position_is_the_last_that_starts_above_it() {
        let mut layout = layout(3);
        layout.update([(0, 50.0), (1, 50.0), (2, 50.0)], (0.0, LEAD, GAP));
        assert_eq!(layout.index_at(0.0), None);
        assert_eq!(layout.index_at(LEAD), Some(0));
        assert_eq!(layout.index_at(LEAD + 59.0), Some(0));
        assert_eq!(layout.index_at(LEAD + 60.0), Some(1));
        assert_eq!(layout.index_at(10_000.0), Some(2));
    }

    #[test]
    fn heights_are_forgotten_when_the_width_or_the_zoom_changes() {
        let mut layout = layout(3);
        layout.update([(0, 50.0), (1, 70.0)], (0.0, LEAD, GAP));
        // The scrollbar's width does not wrap the text again.
        layout.measured_at(799.5, 1.0);
        layout.update([], (0.0, LEAD, GAP));
        assert_eq!(layout.top_of(1), Some(LEAD + 50.0 + GAP));
        layout.measured_at(500.0, 1.0);
        layout.update([], (0.0, LEAD, GAP));
        assert_eq!(layout.top_of(1), Some(LEAD + FIRST_GUESS + GAP));
    }

    #[test]
    fn a_new_document_keeps_the_heights_it_can() {
        let mut layout = layout(3);
        layout.update([(0, 50.0), (1, 70.0), (2, 90.0)], (0.0, LEAD, GAP));
        layout.restart(2);
        layout.update([], (0.0, LEAD, GAP));
        assert_eq!(layout.top_of(2), Some(LEAD + 50.0 + 70.0 + 2.0 * GAP));
        layout.restart(4);
        layout.update([], (0.0, LEAD, GAP));
        // The average of the two kept stands for the two new blocks.
        assert_eq!(
            layout.top_of(4),
            Some(LEAD + 50.0 + 70.0 + 120.0 + 4.0 * GAP)
        );
    }
}
