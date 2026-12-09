//! Where the blocks of the transcript are put, in pixels from the top of the first.
//!
//! Only arithmetic on the number of lines of each block, so that the transcript can be laid out
//! whole at every frame and what is drawn is limited to the blocks and lines in view.

use std::ops::Range;

/// The heights of the parts of a block, in pixels of the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::terminal_panel) struct Sizes {
    /// One line of text of the terminal.
    pub line: f32,
    /// The line above a block with its folder and duration.
    pub meta: f32,
    /// The space above the first line of a block, below its divider.
    pub top: f32,
    /// The space below the last line of a block.
    pub bottom: f32,
    /// The rule between two blocks.
    pub divider: f32,
    /// The line that says how many lines of a collapsed block are hidden.
    pub hidden: f32,
}

/// What the layout needs to know of a block.
#[expect(clippy::struct_excessive_bools, reason = "separate facts of a block")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::terminal_panel) struct Spec {
    /// Names the block.
    pub id: u64,
    /// The prompt at the bottom, which is drawn as the screen has it.
    pub live: bool,
    /// Whether the line with the folder and the duration is above the block.
    pub meta: bool,
    /// The first line of the block in the terminal, counted from the oldest.
    pub start: usize,
    /// The first line of the output.
    pub output_start: usize,
    /// The line after the last one of the block.
    pub end: usize,
    /// The lines drawn for the command: those of the terminal from `start` on, or those of its
    /// text when it is drawn by itself, which are not the same number.
    pub command_rows: usize,
    /// Whether the lines of the command are those of the terminal.
    pub grid_command: bool,
    /// Whether the output is left out for a line that says how much.
    pub collapsed: bool,
}

impl Spec {
    /// The lines of output.
    pub(in crate::terminal_panel) fn output_rows(&self) -> usize {
        self.end.saturating_sub(self.output_start)
    }

    /// Whether the output is shown.
    pub(in crate::terminal_panel) fn shows_output(&self) -> bool {
        !self.collapsed && self.output_rows() > 0
    }

    /// Whether the line that counts the hidden lines is drawn.
    pub(in crate::terminal_panel) fn shows_hidden(&self) -> bool {
        self.collapsed && self.output_rows() > 0
    }

    fn height(&self, sizes: &Sizes, below_first: bool) -> f32 {
        let divider = if below_first { sizes.divider } else { 0.0 };
        let meta = if self.meta { sizes.meta } else { 0.0 };
        let output = if self.shows_output() {
            lines(self.output_rows(), sizes.line)
        } else if self.shows_hidden() {
            sizes.hidden
        } else {
            0.0
        };
        divider + sizes.top + meta + lines(self.command_rows, sizes.line) + output + sizes.bottom
    }
}

/// `count` lines of `line` pixels.
#[expect(clippy::cast_precision_loss, reason = "a count of lines on a screen")]
fn lines(count: usize, line: f32) -> f32 {
    count as f32 * line
}

/// The part of a block a point is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::terminal_panel) enum Region {
    /// The padding above, the divider or the line of the folder.
    Meta,
    /// This line, counted from the first, of the command.
    Command(usize),
    /// This line, counted from the first, of the output.
    Output(usize),
    /// The line of a collapsed block.
    Hidden,
    /// The padding below the last line.
    End,
}

/// The blocks put one below the other.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::terminal_panel) struct Layout {
    sizes: Sizes,
    specs: Vec<Spec>,
    tops: Vec<f32>,
    total: f32,
}

impl Layout {
    pub(in crate::terminal_panel) fn new(specs: Vec<Spec>, sizes: Sizes) -> Self {
        let mut tops = Vec::with_capacity(specs.len());
        let mut total = 0.0;
        for (index, spec) in specs.iter().enumerate() {
            tops.push(total);
            total += spec.height(&sizes, index > 0);
        }
        Self {
            sizes,
            specs,
            tops,
            total,
        }
    }

    pub(in crate::terminal_panel) fn specs(&self) -> &[Spec] {
        &self.specs
    }

    pub(in crate::terminal_panel) fn sizes(&self) -> &Sizes {
        &self.sizes
    }

    /// The height of all the blocks.
    pub(in crate::terminal_panel) fn total(&self) -> f32 {
        self.total
    }

    /// Where block `index` starts and how tall it is.
    pub(in crate::terminal_panel) fn span(&self, index: usize) -> Option<(f32, f32)> {
        let top = *self.tops.get(index)?;
        let bottom = self.tops.get(index + 1).copied().unwrap_or(self.total);
        Some((top, bottom - top))
    }

    /// The blocks that touch the pixels from `from` to `to`.
    pub(in crate::terminal_panel) fn visible(&self, from: f32, to: f32) -> Range<usize> {
        let first = self
            .tops
            .partition_point(|top| *top <= from)
            .saturating_sub(1);
        let last = self.tops.partition_point(|top| *top < to);
        first.min(self.specs.len())..last.max(first).min(self.specs.len())
    }

    /// The block at `y`, and what part of it.
    pub(in crate::terminal_panel) fn locate(&self, y: f32) -> Option<(usize, Region)> {
        if y < 0.0 || y >= self.total {
            return None;
        }
        let index = self.tops.partition_point(|top| *top <= y).checked_sub(1)?;
        let spec = &self.specs[index];
        let mut at = y - self.tops[index];
        if index > 0 {
            at -= self.sizes.divider;
        }
        at -= self.sizes.top;
        if spec.meta {
            at -= self.sizes.meta;
        }
        if at < 0.0 {
            return Some((index, Region::Meta));
        }
        let command = lines(spec.command_rows, self.sizes.line);
        if at < command {
            return Some((index, Region::Command(whole(at / self.sizes.line))));
        }
        at -= command;
        if spec.shows_output() {
            let row = whole(at / self.sizes.line);
            if row < spec.output_rows() {
                return Some((index, Region::Output(row)));
            }
        } else if spec.shows_hidden() && at < self.sizes.hidden {
            return Some((index, Region::Hidden));
        }
        Some((index, Region::End))
    }

    /// Where the first line of the command of block `index` is, from the top of the block.
    pub(in crate::terminal_panel) fn command_offset(&self, index: usize) -> f32 {
        let spec = &self.specs[index];
        let divider = if index > 0 { self.sizes.divider } else { 0.0 };
        let meta = if spec.meta { self.sizes.meta } else { 0.0 };
        divider + self.sizes.top + meta
    }

    /// Where the first line of the output of block `index` is, from the top of the block.
    pub(in crate::terminal_panel) fn output_offset(&self, index: usize) -> f32 {
        self.command_offset(index) + lines(self.specs[index].command_rows, self.sizes.line)
    }

    /// The pixels, from the top of the first block, of the line `row` of the terminal, when a
    /// block shows it.
    pub(in crate::terminal_panel) fn row_top(&self, row: usize) -> Option<f32> {
        let index = self
            .specs
            .partition_point(|spec| spec.start <= row)
            .checked_sub(1)?;
        let spec = &self.specs[index];
        if row >= spec.end {
            return None;
        }
        let top = self.tops[index];
        if row < spec.output_start {
            let at = if spec.grid_command {
                row - spec.start
            } else {
                0
            };
            return Some(top + self.command_offset(index) + lines(at, self.sizes.line));
        }
        if spec.shows_output() {
            let at = row - spec.output_start;
            Some(top + self.output_offset(index) + lines(at, self.sizes.line))
        } else {
            Some(top + self.output_offset(index))
        }
    }
}

/// Which of the `count` lines that start `top` pixels from the top of the first block are in a
/// view of `viewport` pixels that starts at `view_top`.
pub(in crate::terminal_panel) fn visible_rows(
    top: f32,
    count: usize,
    line: f32,
    view_top: f32,
    viewport: f32,
) -> Range<usize> {
    let first = whole((view_top - top) / line).min(count);
    let after = (view_top + viewport - top) / line;
    let last = if after <= 0.0 {
        0
    } else {
        whole(after.ceil()).min(count)
    };
    first..last.max(first)
}

/// The whole number of lines `lines` falls in.
fn whole(lines: f32) -> usize {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "not negative, and a count of lines on a screen"
    )]
    let count = lines.max(0.0) as usize;
    count
}

/// Where the top of the view is, in pixels from the top of the first block: the transcript is
/// laid against the bottom once it is taller than the view, and `scroll` is how far above the
/// bottom the view is.
pub(in crate::terminal_panel) fn view_top(total: f32, viewport: f32, scroll: f32) -> f32 {
    (total - viewport - scroll.max(0.0)).max(0.0)
}

/// `scroll` brought into the range that keeps the view over the blocks.
pub(in crate::terminal_panel) fn clamp_scroll(scroll: f32, total: f32, viewport: f32) -> f32 {
    scroll.clamp(0.0, (total - viewport).max(0.0))
}

/// The scroll that shows the pixels `from` to `to`, moving the view by as little as it can, or
/// `scroll` when they are in view. A span taller than the view shows its top.
pub(in crate::terminal_panel) fn reveal(
    from: f32,
    to: f32,
    total: f32,
    viewport: f32,
    scroll: f32,
) -> f32 {
    let top = view_top(total, viewport, scroll);
    let wanted = if from < top || to - from > viewport {
        from
    } else if to > top + viewport {
        to - viewport
    } else {
        return scroll;
    };
    clamp_scroll(total - viewport - wanted, total, viewport)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZES: Sizes = Sizes {
        line: 20.0,
        meta: 16.0,
        top: 10.0,
        bottom: 12.0,
        divider: 1.0,
        hidden: 18.0,
    };

    fn spec(id: u64, start: usize, command: usize, output: usize) -> Spec {
        Spec {
            id,
            live: false,
            meta: true,
            start,
            output_start: start + command,
            end: start + command + output,
            command_rows: command,
            grid_command: false,
            collapsed: false,
        }
    }

    fn layout() -> Layout {
        Layout::new(
            vec![spec(1, 0, 1, 3), spec(2, 4, 1, 0), spec(3, 5, 2, 10)],
            SIZES,
        )
    }

    #[test]
    fn blocks_are_as_tall_as_their_lines_and_only_those_after_the_first_have_a_divider() {
        let layout = layout();
        // 10 + 16 + 20 + 60 + 12, then 1 + 10 + 16 + 20 + 12, then 1 + 10 + 16 + 40 + 200 + 12.
        assert_eq!(layout.span(0), Some((0.0, 118.0)));
        assert_eq!(layout.span(1), Some((118.0, 59.0)));
        assert_eq!(layout.span(2), Some((177.0, 279.0)));
        assert!((layout.total() - 456.0).abs() < f32::EPSILON);
        assert_eq!(layout.span(3), None);
    }

    #[test]
    fn a_collapsed_block_has_one_line_for_its_output() {
        let mut collapsed = spec(1, 0, 1, 100);
        collapsed.collapsed = true;
        let layout = Layout::new(vec![collapsed], SIZES);
        assert!((layout.total() - (10.0 + 16.0 + 20.0 + 18.0 + 12.0)).abs() < f32::EPSILON);
        let (_, region) = layout.locate(10.0 + 16.0 + 20.0 + 5.0).expect("inside");
        assert_eq!(region, Region::Hidden);
    }

    #[test]
    fn a_collapsed_block_without_output_has_no_such_line() {
        let mut empty = spec(1, 0, 1, 0);
        empty.collapsed = true;
        let layout = Layout::new(vec![empty], SIZES);
        assert!((layout.total() - (10.0 + 16.0 + 20.0 + 12.0)).abs() < f32::EPSILON);
    }

    #[test]
    fn the_blocks_in_view_are_found_by_their_pixels() {
        let layout = layout();
        assert_eq!(layout.visible(0.0, 50.0), 0..1);
        assert_eq!(layout.visible(100.0, 130.0), 0..2);
        assert_eq!(layout.visible(118.0, 177.0), 1..2);
        assert_eq!(layout.visible(120.0, 400.0), 1..3);
        assert_eq!(layout.visible(0.0, 1000.0), 0..3);
        assert_eq!(layout.visible(900.0, 1000.0), 2..3);
        assert_eq!(Layout::new(Vec::new(), SIZES).visible(0.0, 100.0), 0..0);
    }

    #[test]
    fn a_point_is_on_the_part_of_the_block_it_falls_in() {
        let layout = layout();
        assert_eq!(layout.locate(5.0), Some((0, Region::Meta)));
        assert_eq!(
            layout.locate(10.0 + 16.0 + 1.0),
            Some((0, Region::Command(0)))
        );
        assert_eq!(
            layout.locate(10.0 + 16.0 + 20.0),
            Some((0, Region::Output(0)))
        );
        assert_eq!(
            layout.locate(10.0 + 16.0 + 20.0 + 45.0),
            Some((0, Region::Output(2)))
        );
        // The padding under the output belongs to the block.
        assert_eq!(layout.locate(110.0), Some((0, Region::End)));
        // The second block starts after the first, with its divider, padding and line of folder.
        assert_eq!(
            layout.locate(118.0 + 1.0 + 10.0 + 16.0 + 5.0),
            Some((1, Region::Command(0)))
        );
        assert_eq!(layout.locate(-1.0), None);
        assert_eq!(layout.locate(layout.total()), None);
    }

    #[test]
    fn the_lines_of_the_terminal_are_found_in_the_block_that_has_them() {
        let layout = layout();
        let output = layout.row_top(1).expect("shown");
        assert!((output - (10.0 + 16.0 + 20.0)).abs() < f32::EPSILON);
        let third = layout.row_top(3).expect("shown");
        assert!((third - (10.0 + 16.0 + 20.0 + 40.0)).abs() < f32::EPSILON);
        // The command of a block drawn as text is a line in the terminal that is not its own.
        assert!(layout.row_top(0).is_some());
        assert_eq!(layout.row_top(1000), None);
    }

    #[test]
    fn the_lines_of_a_command_drawn_by_the_terminal_are_where_it_draws_them() {
        let mut shell = spec(1, 10, 3, 2);
        shell.grid_command = true;
        let layout = Layout::new(vec![shell], SIZES);
        let first = layout.row_top(10).expect("shown");
        let third = layout.row_top(12).expect("shown");
        assert!((third - first - 40.0).abs() < f32::EPSILON);
    }

    #[test]
    fn only_the_lines_in_view_are_taken_of_a_long_output() {
        // 1000 lines of 20 pixels from 100, in a view of 300 pixels that starts at 5100.
        assert_eq!(visible_rows(100.0, 1000, 20.0, 5100.0, 300.0), 250..265);
        // A view that starts above the lines and ends in them.
        assert_eq!(visible_rows(100.0, 1000, 20.0, 0.0, 150.0), 0..3);
        // One that ends before them, and one that starts after them.
        assert_eq!(visible_rows(100.0, 10, 20.0, 0.0, 50.0), 0..0);
        assert_eq!(visible_rows(100.0, 10, 20.0, 900.0, 50.0), 10..10);
        // The whole of a short output.
        assert_eq!(visible_rows(0.0, 4, 20.0, 0.0, 300.0), 0..4);
    }

    #[test]
    fn a_short_transcript_stays_at_the_top_and_a_long_one_at_the_bottom() {
        assert!(view_top(100.0, 300.0, 0.0).abs() < f32::EPSILON);
        assert!((view_top(1000.0, 300.0, 0.0) - 700.0).abs() < f32::EPSILON);
        assert!((view_top(1000.0, 300.0, 250.0) - 450.0).abs() < f32::EPSILON);
        assert!((clamp_scroll(900.0, 1000.0, 300.0) - 700.0).abs() < f32::EPSILON);
        assert!(clamp_scroll(-5.0, 1000.0, 300.0).abs() < f32::EPSILON);
        assert!(clamp_scroll(50.0, 100.0, 300.0).abs() < f32::EPSILON);
    }

    #[test]
    fn revealing_moves_the_view_as_little_as_it_can() {
        // Already in view: nothing moves.
        assert!((reveal(800.0, 900.0, 1000.0, 300.0, 0.0)).abs() < f32::EPSILON);
        // Above the view: its top is put at the top of the view.
        let scroll = reveal(100.0, 200.0, 1000.0, 300.0, 0.0);
        assert!((view_top(1000.0, 300.0, scroll) - 100.0).abs() < f32::EPSILON);
        // Below the view: its bottom is put at the bottom of the view.
        let scroll = reveal(500.0, 600.0, 1000.0, 300.0, 700.0);
        assert!((view_top(1000.0, 300.0, scroll) - 300.0).abs() < f32::EPSILON);
        // Taller than the view: its top shows.
        let scroll = reveal(100.0, 900.0, 1000.0, 300.0, 0.0);
        assert!((view_top(1000.0, 300.0, scroll) - 100.0).abs() < f32::EPSILON);
    }
}
