//! Sticky scroll: which headers stay pinned at the top of the view, and how
//! the end of their scope pushes the last of them out.
//!
//! The scopes are the fold ranges. Choosing the headers costs a binary search
//! plus a walk up the enclosing scopes, however long the file is.

use vireo_language::{FoldKind, FoldRange};

use crate::geometry::{count_f32, floor_index};

/// Rows of slack when comparing positions that went through a division.
const EPSILON: f32 = 1e-3;

/// How lines map to display rows once long lines wrap and folded ones hide.
pub(crate) trait LineRows {
    /// The row after the last of line `line`, block rows below it included.
    fn end_of(&self, line: usize) -> usize;

    /// The line that has display row `row`.
    fn line_at(&self, row: usize) -> usize;
}

/// For each of the sorted, nested `ranges`, the one it is directly inside.
/// Ranges looked at, going back from a header, for the signature it closes.
const SIGNATURE_SEARCH: usize = 64;

pub(crate) fn parents(ranges: &[FoldRange]) -> Vec<Option<usize>> {
    let mut out = Vec::with_capacity(ranges.len());
    let mut open: Vec<usize> = Vec::new();
    for (index, range) in ranges.iter().enumerate() {
        while open.last().is_some_and(|&at| ranges[at].end < range.start) {
            open.pop();
        }
        out.push(open.last().copied());
        open.push(index);
    }
    out
}

/// The ranges of a document and how they nest.
#[derive(Clone, Copy)]
pub(crate) struct Scopes<'a> {
    ranges: &'a [FoldRange],
    parents: &'a [Option<usize>],
}

/// The headers pinned at the top of the view.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Stack {
    /// The line of each header, outermost first.
    pub lines: Vec<usize>,
    /// How many rows the end of the last scope has pushed the last header
    /// up, from none to a whole row.
    pub lift: f32,
}

impl Stack {
    /// Rows the pinned headers take, the push included.
    pub(crate) fn height(&self) -> f32 {
        count_f32(self.lines.len()) - self.lift
    }
}

/// Whether `range` can pin its header: runs of comments and imports have no
/// header worth keeping in view.
pub(crate) fn pins_by_kind(range: &FoldRange) -> bool {
    !matches!(range.kind, FoldKind::Comment | FoldKind::Imports)
}

impl<'a> Scopes<'a> {
    /// `ranges`, which must be sorted and nested, with their `parents`.
    pub(crate) fn new(ranges: &'a [FoldRange], parents: &'a [Option<usize>]) -> Self {
        debug_assert_eq!(ranges.len(), parents.len());
        Self { ranges, parents }
    }

    /// The headers to pin when the view is scrolled `scroll` rows down, at
    /// most `limit` of them, of the scopes `pins` accepts.
    ///
    /// The header in slot `n`, counting from 0, is that of a scope that
    /// covers the point `n` rows under the top of the view although its
    /// header is above that point: the headers above it hide the rows where
    /// it would otherwise show. The innermost of the scopes pinned so far
    /// leaves when its end reaches the bottom of its slot, sliding up first.
    pub(crate) fn stack(
        &self,
        rows: &impl LineRows,
        scroll: f32,
        limit: usize,
        pins: impl Fn(&FoldRange) -> bool,
    ) -> Stack {
        let mut picked: Vec<usize> = Vec::with_capacity(limit);
        let mut chain = Vec::new();
        for slot in 0..limit {
            self.chain_at(rows, scroll + count_f32(slot), &pins, &mut chain);
            match chain.get(slot) {
                Some(&scope) if chain[..slot] == picked[..] => picked.push(scope),
                _ => break,
            }
        }
        let lift = picked.last().map_or(0.0, |&last| {
            let end = count_f32(rows.end_of(self.ranges[last].end)) - scroll;
            (count_f32(picked.len()) - end).clamp(0.0, 1.0)
        });
        Stack {
            lines: picked
                .into_iter()
                .map(|scope| self.ranges[scope].start)
                .collect(),
            lift,
        }
    }

    /// The first line of the scope that ends just above `header`, when there
    /// is one: for a header that only closes a signature spread over several
    /// lines, such as `) {`, that is the line the signature starts on.
    pub(crate) fn opened_before(&self, header: usize) -> Option<usize> {
        let end = header.checked_sub(1)?;
        let below = self.ranges.partition_point(|range| range.start < header);
        // Ranges nested in the signature sit between it and the header, so
        // only a few are passed on the way back.
        self.ranges[..below]
            .iter()
            .rev()
            .take(SIGNATURE_SEARCH)
            .find(|range| range.end == end)
            .map(|range| range.start)
    }

    /// Fills `chain` with the scopes that cover row position `y` and start
    /// above it, outermost first, leaving out those `pins` rejects.
    fn chain_at(
        &self,
        rows: &impl LineRows,
        y: f32,
        pins: &impl Fn(&FoldRange) -> bool,
        chain: &mut Vec<usize>,
    ) {
        chain.clear();
        // The last row that begins above `y`; its line is the last that can
        // have a header there.
        let Some(last) = floor_index((y - EPSILON).ceil()).checked_sub(1) else {
            return;
        };
        let line = rows.line_at(last);
        let below = self.ranges.partition_point(|range| range.start <= line);
        let mut at = below.checked_sub(1);
        // The nearest range before may have ended already; one of those
        // around it may still go on.
        while let Some(index) = at {
            if count_f32(rows.end_of(self.ranges[index].end)) > y + EPSILON {
                break;
            }
            at = self.parents[index];
        }
        while let Some(index) = at {
            if pins(&self.ranges[index]) {
                chain.push(index);
            }
            at = self.parents[index];
        }
        chain.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows that are the lines, as without wrapping or folding.
    struct Plain;

    impl LineRows for Plain {
        fn end_of(&self, line: usize) -> usize {
            line + 1
        }

        fn line_at(&self, row: usize) -> usize {
            row
        }
    }

    fn range(start: usize, end: usize) -> FoldRange {
        FoldRange {
            start,
            end,
            kind: FoldKind::Other,
        }
    }

    fn lines(ranges: &[FoldRange], scroll: f32, limit: usize) -> Stack {
        let parents = parents(ranges);
        Scopes::new(ranges, &parents).stack(&Plain, scroll, limit, pins_by_kind)
    }

    /// `mod` 0..=99 holding `fn a` 10..=30 with `if` 12..=20, and `fn b`
    /// 40..=60.
    fn nested() -> Vec<FoldRange> {
        vec![range(0, 99), range(10, 30), range(12, 20), range(40, 60)]
    }

    #[test]
    fn a_header_closing_a_signature_finds_where_it_opened() {
        // `fn f(` on 10 with its arguments to 13, `) {` on 14 opening the body.
        let ranges = vec![range(10, 13), range(11, 12), range(14, 30)];
        let parents = parents(&ranges);
        let scopes = Scopes::new(&ranges, &parents);
        assert_eq!(scopes.opened_before(14), Some(10));
        assert_eq!(scopes.opened_before(10), None);
        assert_eq!(scopes.opened_before(0), None);
    }

    #[test]
    fn parents_follow_the_nesting() {
        assert_eq!(
            parents(&nested()),
            [None, Some(0), Some(1), Some(0)],
            "siblings share a parent"
        );
        assert_eq!(parents(&[]), Vec::<Option<usize>>::new());
        let flat = [range(0, 3), range(5, 8)];
        assert_eq!(parents(&flat), [None, None]);
    }

    #[test]
    fn nothing_is_pinned_at_the_top_of_the_text() {
        assert_eq!(lines(&nested(), 0.0, 5), Stack::default());
        assert_eq!(lines(&[], 50.0, 5), Stack::default());
    }

    #[test]
    fn the_headers_of_the_scopes_around_the_top_line_stack_outermost_first() {
        // Row 15 is inside the `if`, which is inside `fn a`, in the `mod`.
        // The `if` header is above the top, so all three pin; the headers
        // under the first two are where the rest of the stack shows.
        let stack = lines(&nested(), 15.0, 5);
        assert_eq!(stack.lines, [0, 10, 12]);
        assert!(stack.lift.abs() < f32::EPSILON);
        assert!((stack.height() - 3.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_header_still_in_view_does_not_pin() {
        // The header of `fn a` is on row 10, one row under the first slot at
        // scroll 9: only the module encloses the top row.
        assert_eq!(lines(&nested(), 9.0, 5).lines, [0]);
        assert_eq!(lines(&nested(), 9.0 + 1e-5, 5).lines, [0]);
        // Scrolled further it is above the second slot and pins there.
        assert_eq!(lines(&nested(), 9.5, 5).lines, [0, 10]);
        assert_eq!(lines(&nested(), 10.0, 5).lines, [0, 10]);
    }

    #[test]
    fn headers_hidden_under_the_stack_join_it() {
        // The `if` header on row 12 is above the third slot from scroll 10
        // on, since the two headers over it cover its row.
        assert_eq!(lines(&nested(), 10.5, 5).lines, [0, 10, 12]);
        assert_eq!(lines(&nested(), 11.0, 5).lines, [0, 10, 12]);
    }

    #[test]
    fn the_limit_keeps_the_outermost_headers() {
        assert_eq!(lines(&nested(), 15.0, 2).lines, [0, 10]);
        assert_eq!(lines(&nested(), 15.0, 0), Stack::default());
    }

    #[test]
    fn comments_and_imports_never_pin() {
        let mut ranges = nested();
        ranges[1].kind = FoldKind::Comment;
        ranges[2].kind = FoldKind::Imports;
        assert_eq!(lines(&ranges, 15.0, 5).lines, [0]);
    }

    #[test]
    fn the_caller_can_reject_scopes() {
        let ranges = nested();
        let parents = parents(&ranges);
        let scopes = Scopes::new(&ranges, &parents);
        // Only the function: without the module around it, it takes slot 0.
        let stack = scopes.stack(&Plain, 15.0, 5, |range| range.start == 10);
        assert_eq!(stack.lines, [10]);
    }

    #[test]
    fn the_end_of_a_scope_pushes_its_header_up_before_it_leaves() {
        // `fn b` covers rows 40..=60, so its end row 60 ends at 61. With the
        // view 59 rows down, `mod` pins in slot 0 and `fn b` in slot 1;
        // the second slot's bottom is 61 - 59 = 2 rows down: not pushed.
        let stack = lines(&nested(), 59.0, 5);
        assert_eq!(stack.lines, [0, 40]);
        assert!(stack.lift.abs() < f32::EPSILON);
        // A quarter of a row further, 1.75 rows are left for two slots.
        let stack = lines(&nested(), 59.25, 5);
        assert_eq!(stack.lines, [0, 40]);
        assert!((stack.lift - 0.25).abs() < 1e-4);
        assert!((stack.height() - 1.75).abs() < 1e-4);
        // Once less than one row is left past the top slot, the scope no
        // longer covers the second slot and the stack shrinks to the module.
        let stack = lines(&nested(), 60.0, 5);
        assert_eq!(stack.lines, [0]);
        assert!(stack.lift.abs() < f32::EPSILON);
        assert_eq!(lines(&nested(), 61.0, 5).lines, [0]);
    }

    #[test]
    fn the_stack_height_is_continuous_while_the_last_header_leaves() {
        let before = lines(&nested(), 59.99, 5);
        let after = lines(&nested(), 60.0, 5);
        assert!((before.height() - after.height()).abs() < 0.02);
    }

    #[test]
    fn a_header_clicked_into_the_slot_of_its_depth_does_not_pin_again() {
        // Scrolling `fn a` (row 10) to the second row of the view keeps only
        // the module above it, however the division rounds.
        for scroll in [9.0_f32, 9.0 + 1e-5, 9.0 - 1e-5] {
            assert_eq!(lines(&nested(), scroll, 5).lines, [0], "{scroll}");
        }
    }

    #[test]
    fn scopes_that_ended_before_the_top_do_not_pin() {
        // Between the two functions only the module is around.
        assert_eq!(lines(&nested(), 35.0, 5).lines, [0]);
        // Far from the module's header, a sibling that ended is skipped
        // without scanning the ranges inside it.
        let mut ranges = vec![range(0, 9999)];
        ranges.extend((0..3000).map(|n| range(1 + 3 * n, 3 * n + 2)));
        assert_eq!(lines(&ranges, 9000.0, 5).lines, [0]);
    }

    /// The headers pinned at `scroll` rows down in `text` of `language`, with
    /// the scopes the syntax tree gives.
    fn pinned_in(language: &str, text: &str, scroll: f32) -> Vec<usize> {
        let language = vireo_language::LanguageRegistry::new()
            .by_name(language)
            .expect("bundled");
        let rope = ropey::Rope::from_str(text);
        let syntax = vireo_language::Syntax::parse(
            language,
            &rope,
            None,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("parse");
        lines(&syntax.fold_ranges(&rope), scroll, 5).lines
    }

    #[test]
    fn a_lockfile_pins_its_entries_and_not_its_first_lines() {
        let mut text = "\
---
lockfileVersion: '9.0'

settings:
  autoInstallPeers: true

snapshots:

"
        .to_owned();
        for n in 0..20 {
            text.push_str(
                &"  pkgN@1.0.0:\n    optionalDependencies:\n      a: 1\n      b: 2\n\n"
                    .replace('N', &n.to_string()),
            );
        }
        // `snapshots:` is on line 6; entry 7 starts on line 8 + 5 * 7 = 43,
        // its `optionalDependencies:` on 44 and its last line is 46.
        for scroll in [44.0, 44.5] {
            assert_eq!(pinned_in("YAML", &text, scroll), [6, 43, 44], "{scroll}");
        }
        // Once the key is the top row only its entry encloses the rest.
        assert_eq!(pinned_in("YAML", &text, 45.0), [6, 43]);
        // In the first entry of `settings`, only that mapping's key pins.
        assert_eq!(pinned_in("YAML", &text, 4.0), [3]);
    }

    #[test]
    fn rust_pins_the_function_and_the_blocks_inside_it() {
        let text = "\
impl S {
    fn f(&self) {
        if ok {
            a();
            b();
            c();
        }
    }
}
";
        assert_eq!(pinned_in("Rust", text, 4.0), [0, 1, 2]);
        assert_eq!(pinned_in("Rust", text, 0.0), Vec::<usize>::new());
    }

    /// Rows where lines 3..=6 are folded into line 2, so line 7 is on
    /// row 3.
    struct Folded;

    impl LineRows for Folded {
        fn end_of(&self, line: usize) -> usize {
            let next = line + 1;
            next.saturating_sub(4).max(next.min(3))
        }

        fn line_at(&self, row: usize) -> usize {
            if row < 3 { row } else { row + 4 }
        }
    }

    #[test]
    fn rows_come_from_the_display_not_the_lines() {
        let ranges = [range(0, 20), range(2, 6)];
        let parents = parents(&ranges);
        let scopes = Scopes::new(&ranges, &parents);
        // The folded scope takes no room under its header: row 3 is line 7,
        // past its end, so only the outer scope pins.
        assert_eq!(scopes.stack(&Folded, 3.0, 5, pins_by_kind).lines, [0]);
        assert_eq!(scopes.stack(&Folded, 2.5, 5, pins_by_kind).lines, [0]);
        // Above the fold the header is still in view.
        assert_eq!(scopes.stack(&Folded, 2.0, 5, pins_by_kind).lines, [0]);
    }
}
