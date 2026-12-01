//! Folding: which stretches of lines can fold, which are folded, and how
//! both follow the edits made to the text.

use vireo_editor_core::{Buffer, TextChange};
use vireo_language::{FoldKind, FoldRange, normalize};

use crate::edit_map::{Run, Span, moves_lines};
use crate::rows::HiddenLines;
use crate::sticky::{Scopes, parents};

/// A folded stretch: the lines after `start` up to and including `end` are
/// hidden. Anchored to lines, so it follows edits above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Folded {
    pub start: usize,
    pub end: usize,
}

/// The ranges a document can fold and the ones folded.
#[derive(Default)]
pub(crate) struct Folds {
    /// Sorted by start line, one range per line, properly nested.
    ranges: Vec<FoldRange>,
    /// The range each of `ranges` is directly inside.
    parents: Vec<Option<usize>>,
    /// Sorted by start line. A fold inside another is kept while the outer
    /// one hides it, so unfolding the outer one shows it folded.
    folded: Vec<Folded>,
    hidden: HiddenLines,
    /// The buffer version both lists are in step with.
    version: u64,
    /// Whether `ranges` came from a language server.
    from_server: bool,
}

/// How deep each of the sorted, nested ranges lies, counting the outermost
/// ones as level 1; `parents` is what [`parents`] gives for them.
fn levels(parents: &[Option<usize>]) -> Vec<usize> {
    let mut levels: Vec<usize> = Vec::with_capacity(parents.len());
    for parent in parents {
        // A range is always after the one it is inside.
        levels.push(parent.map_or(1, |at| levels[at] + 1));
    }
    levels
}

/// Where lines `start..=end` end up after `change`, or `None` when the
/// line they start on is gone or nothing is left to hide.
///
/// Text inserted ahead of a line, at its very start, pushes the line down
/// rather than becoming part of it.
pub(crate) fn map_lines(start: usize, end: usize, change: &TextChange) -> Option<(usize, usize)> {
    let first = change.start_point.row;
    let old_last = change.old_end_point.row;
    let new_last = change.new_end_point.row;
    let pushes = change.start == change.old_end && change.start_point.column == 0;
    let moved = |line: usize| line - old_last + new_last;
    let (start, end) = if pushes && start >= first {
        (moved(start), moved(end))
    } else {
        let start = match start {
            line if line <= first => line,
            line if line <= old_last => return None,
            line => moved(line),
        };
        let end = match end {
            line if line < first => line,
            line if line < old_last => line.min(new_last),
            line if line == old_last => new_last,
            line => moved(line),
        };
        (start, end)
    };
    (end > start).then_some((start, end))
}

/// Where lines `start..=end` end up after all the changes of `run`, or
/// `None` when one of them removes them. The same as mapping them through
/// the changes one by one, but the changes far from the lines are jumped
/// over rather than visited.
fn map_through(run: &Run<'_>, mut start: usize, mut end: usize) -> Option<(usize, usize)> {
    let mut at = 0;
    while at < run.len() {
        if start > run.span(at).old_end {
            // Below this change, so below the rest: they only move the lines.
            return Some((run.shifted(at, start), run.shifted(at, end)));
        }
        let near = run.skip_above(at, end);
        if near > at {
            at = near;
            continue;
        }
        (start, end) = map_lines(start, end, run.change(at))?;
        at += 1;
    }
    Some((start, end))
}

/// Maps `lines`, which are sorted by start, through `changes`; those that
/// do not survive are dropped.
fn map_all<T>(
    items: &mut Vec<T>,
    changes: &[TextChange],
    lines: impl Fn(&T) -> (usize, usize),
    with: impl Fn(&mut T, usize, usize),
) {
    // Typing at a thousand cursors would otherwise walk every item a
    // thousand times to change nothing, or to move it.
    let moving: Vec<TextChange> = changes.iter().copied().filter(moves_lines).collect();
    for run in Run::split(&moving, Span::lines) {
        items.retain_mut(|item| {
            let (start, end) = lines(item);
            map_through(&run, start, end).is_some_and(|(start, end)| {
                with(item, start, end);
                true
            })
        });
    }
}

/// Maps `ranges` through `changes`; those that do not survive are dropped.
fn map_ranges(ranges: &mut Vec<FoldRange>, changes: &[TextChange]) {
    map_all(
        ranges,
        changes,
        |range| (range.start, range.end),
        |range, start, end| {
            range.start = start;
            range.end = end;
        },
    );
}

impl Folds {
    /// The lines folded away.
    pub(crate) fn hidden(&self) -> &HiddenLines {
        &self.hidden
    }

    /// Whether anything is folded.
    pub(crate) fn any_folded(&self) -> bool {
        !self.folded.is_empty()
    }

    /// The folded stretches, sorted by start.
    pub(crate) fn folded(&self) -> &[Folded] {
        &self.folded
    }

    /// Folds the stretches `(first line, last line)` of `stretches` that lie
    /// within the text, as saved from an earlier run. Returns whether any
    /// folded.
    pub(crate) fn restore(&mut self, buffer: &Buffer, stretches: &[(usize, usize)]) -> bool {
        self.sync(buffer);
        let last = buffer.line_count().saturating_sub(1);
        let before = self.folded.len();
        self.folded.extend(
            stretches
                .iter()
                .filter(|(start, end)| start < end && *end <= last)
                .map(|&(start, end)| Folded { start, end }),
        );
        self.folded.sort_by_key(|fold| fold.start);
        self.refresh_hidden();
        self.folded.len() != before
    }

    /// Whether the ranges come from a language server.
    /// The ranges that can fold, the version of the text they are for and
    /// whether a server gave them, for another view of the document.
    pub(crate) fn shared_ranges(&self) -> Option<(Vec<FoldRange>, u64, bool)> {
        (!self.ranges.is_empty()).then(|| (self.ranges.clone(), self.version, self.from_server))
    }

    pub(crate) fn has_server_ranges(&self) -> bool {
        self.from_server
    }

    /// The ranges as the scopes around a line.
    pub(crate) fn scopes(&self) -> Scopes<'_> {
        Scopes::new(&self.ranges, &self.parents)
    }

    /// The range that starts on `line`.
    pub(crate) fn range_at(&self, line: usize) -> Option<&FoldRange> {
        let at = self
            .ranges
            .binary_search_by_key(&line, |range| range.start)
            .ok()?;
        self.ranges.get(at)
    }

    /// Whether a range can fold at `line`: one around it that is not folded yet.
    pub(crate) fn can_fold(&self, line: usize) -> bool {
        self.target(line).is_some()
    }

    /// Whether the document has ranges that can fold.
    pub(crate) fn has_ranges(&self) -> bool {
        !self.ranges.is_empty()
    }

    /// The stretch folded into `line`.
    pub(crate) fn folded_at(&self, line: usize) -> Option<Folded> {
        let at = self
            .folded
            .binary_search_by_key(&line, |fold| fold.start)
            .ok()?;
        self.folded.get(at).copied()
    }

    /// Brings ranges and folds along the edits made since the last call.
    /// When the changes are no longer known, both start over.
    pub(crate) fn sync(&mut self, buffer: &Buffer) {
        let version = buffer.version();
        if self.version == version {
            return;
        }
        if let Some(changes) = buffer.changes_since(self.version) {
            if !changes.iter().any(moves_lines) {
                self.version = version;
                return;
            }
            map_ranges(&mut self.ranges, &changes);
            map_all(
                &mut self.folded,
                &changes,
                |fold| (fold.start, fold.end),
                |fold, start, end| *fold = Folded { start, end },
            );
        } else {
            self.ranges.clear();
            self.folded.clear();
        }
        self.version = version;
        self.refresh_nesting();
        self.refresh_hidden();
    }

    /// Takes `ranges`, which were computed for buffer `version`, as the
    /// ranges that can fold. Folds that start on the same line as a range
    /// take its end, so they follow the structure of the code.
    pub(crate) fn install(
        &mut self,
        mut ranges: Vec<FoldRange>,
        version: u64,
        buffer: &Buffer,
        from_server: bool,
    ) {
        self.sync(buffer);
        let Some(changes) = buffer.changes_since(version) else {
            return;
        };
        map_ranges(&mut ranges, &changes);
        let ranges = normalize(ranges, buffer.line_count(), |line| {
            buffer.line(line).chars().all(char::is_whitespace)
        });
        for fold in &mut self.folded {
            if let Ok(at) = ranges.binary_search_by_key(&fold.start, |range| range.start) {
                fold.end = ranges[at].end;
            }
        }
        self.ranges = ranges;
        self.from_server = from_server;
        self.refresh_nesting();
        self.refresh_hidden();
    }

    /// Forgets the ranges that can fold, keeping what is folded.
    pub(crate) fn clear_ranges(&mut self) {
        self.ranges.clear();
        self.parents.clear();
        self.from_server = false;
    }

    /// The innermost range around `line` that is not folded yet.
    fn target(&self, line: usize) -> Option<Folded> {
        let above = self.ranges.partition_point(|range| range.start <= line);
        self.ranges[..above]
            .iter()
            .rev()
            .find(|range| range.end >= line && self.folded_at(range.start).is_none())
            .map(|range| Folded {
                start: range.start,
                end: range.end,
            })
    }

    /// Folds the innermost range around each of `lines` that is not folded
    /// yet. Lines in one range fold it once. Returns whether anything was
    /// folded.
    pub(crate) fn fold_lines(&mut self, lines: &[usize]) -> bool {
        let mut found: Vec<Folded> = lines.iter().filter_map(|line| self.target(*line)).collect();
        found.sort_by_key(|fold| fold.start);
        found.dedup();
        self.folded.extend(found.iter().copied());
        self.folded.sort_by_key(|fold| fold.start);
        self.refresh_hidden();
        !found.is_empty()
    }

    /// Unfolds the range folded into `line`.
    pub(crate) fn unfold_at(&mut self, line: usize) -> bool {
        let Ok(at) = self.folded.binary_search_by_key(&line, |fold| fold.start) else {
            return false;
        };
        self.folded.remove(at);
        self.refresh_hidden();
        true
    }

    /// Folds the range at `line` or unfolds it, as the line asks.
    pub(crate) fn toggle(&mut self, line: usize) -> bool {
        self.unfold_at(line) || self.fold_lines(&[line])
    }

    /// Folds every range. Returns whether that changed anything.
    pub(crate) fn fold_all(&mut self) -> bool {
        let all: Vec<Folded> = self
            .ranges
            .iter()
            .map(|range| Folded {
                start: range.start,
                end: range.end,
            })
            .collect();
        let changed = all != self.folded;
        self.folded = all;
        self.refresh_hidden();
        changed
    }

    /// Folds every range at nesting `level`, the outermost ones being level 1,
    /// and opens the ranges around them so the folded ones show. Folds
    /// deeper down stay as they are. Returns whether anything changed.
    pub(crate) fn fold_level(&mut self, level: usize) -> bool {
        let levels = levels(&self.parents);
        let enclosing: Vec<usize> = self.at_levels(&levels, |at| at < level);
        let target: Vec<Folded> = self
            .ranges
            .iter()
            .zip(&levels)
            .filter(|&(_, &at)| at == level)
            .map(|(range, _)| Folded {
                start: range.start,
                end: range.end,
            })
            .collect();
        let before = self.folded.clone();
        self.folded
            .retain(|fold| enclosing.binary_search(&fold.start).is_err());
        self.add_folds(target);
        self.folded != before
    }

    /// Folds every range that holds comments. Returns whether anything changed.
    pub(crate) fn fold_comments(&mut self) -> bool {
        let found: Vec<Folded> = self
            .ranges
            .iter()
            .filter(|range| range.kind == FoldKind::Comment)
            .map(|range| Folded {
                start: range.start,
                end: range.end,
            })
            .collect();
        let before = self.folded.len();
        self.add_folds(found);
        self.folded.len() != before
    }

    /// Folds every range except those that include one of the sorted `lines`,
    /// which are opened. Returns whether anything changed.
    pub(crate) fn fold_except(&mut self, lines: &[usize]) -> bool {
        let keeps = |range: &FoldRange| {
            let at = lines.partition_point(|line| *line < range.start);
            lines.get(at).is_some_and(|line| *line <= range.end)
        };
        let all: Vec<Folded> = self
            .ranges
            .iter()
            .filter(|range| !keeps(range))
            .map(|range| Folded {
                start: range.start,
                end: range.end,
            })
            .collect();
        let changed = all != self.folded;
        self.folded = all;
        self.refresh_hidden();
        changed
    }

    /// The start lines, in order, of the ranges whose level `wanted` accepts.
    fn at_levels(&self, levels: &[usize], wanted: impl Fn(usize) -> bool) -> Vec<usize> {
        self.ranges
            .iter()
            .zip(levels)
            .filter(|&(_, &level)| wanted(level))
            .map(|(range, _)| range.start)
            .collect()
    }

    /// Adds `found` to the folds, keeping them sorted and without repeats.
    fn add_folds(&mut self, found: Vec<Folded>) {
        self.folded.extend(found);
        self.folded.sort_by_key(|fold| fold.start);
        self.refresh_hidden();
    }

    /// Unfolds everything; returns whether anything was folded.
    pub(crate) fn unfold_all(&mut self) -> bool {
        let any = self.any_folded();
        self.folded.clear();
        self.refresh_hidden();
        any
    }

    /// Unfolds the folds that hide `line` and that `keep` does not want
    /// to stay. Returns whether any opened.
    pub(crate) fn reveal(&mut self, line: usize, keep: impl Fn(Folded) -> bool) -> bool {
        let before = self.folded.len();
        self.folded
            .retain(|fold| !(fold.start < line && line <= fold.end) || keep(*fold));
        let opened = self.folded.len() != before;
        if opened {
            self.refresh_hidden();
        }
        opened
    }

    /// Recomputes which range each one is inside after they changed.
    fn refresh_nesting(&mut self) {
        self.parents = parents(&self.ranges);
    }

    /// Recomputes the hidden lines: the stretches the outermost folds cover.
    fn refresh_hidden(&mut self) {
        self.folded.dedup_by_key(|fold| fold.start);
        let mut hidden: Vec<std::ops::Range<usize>> = Vec::new();
        for fold in &self.folded {
            let lines = fold.start + 1..fold.end + 1;
            match hidden.last_mut() {
                Some(last) if lines.start <= last.end => last.end = last.end.max(lines.end),
                _ => hidden.push(lines),
            }
        }
        let hidden = HiddenLines::new(hidden);
        if hidden != self.hidden {
            self.hidden = hidden;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use vireo_editor_core::Edit;
    use vireo_language::FoldKind;

    use crate::edit_map::testing::{Rng, numbered_lines, random_edits};

    use super::*;

    fn range(start: usize, end: usize) -> FoldRange {
        FoldRange {
            start,
            end,
            kind: FoldKind::Other,
        }
    }

    /// A buffer of `lines` numbered lines.
    fn buffer(lines: usize) -> Buffer {
        let mut text = String::new();
        for n in 0..lines {
            writeln!(text, "line {n}").expect("a string takes writes");
        }
        Buffer::new(&text)
    }

    fn folds(buffer: &Buffer, ranges: &[(usize, usize)]) -> Folds {
        let mut folds = Folds::default();
        folds.sync(buffer);
        let ranges = ranges
            .iter()
            .map(|&(start, end)| range(start, end))
            .collect();
        folds.install(ranges, buffer.version(), buffer, false);
        folds
    }

    fn hidden(folds: &Folds) -> Vec<usize> {
        (0..40)
            .filter(|line| folds.hidden().contains(*line))
            .collect()
    }

    fn edit(buffer: &mut Buffer, from: usize, to: usize, text: &str) {
        buffer
            .edit(vec![Edit {
                range: from..to,
                text: text.to_owned(),
            }])
            .expect("valid edit");
    }

    /// The offset of the start of `line` in a buffer of numbered lines.
    fn at(buffer: &Buffer, line: usize) -> usize {
        buffer.rope().line_to_byte(line)
    }

    /// Ranges nested three deep in two places:
    ///
    /// ```text
    /// 0..=9
    ///   1..=4       5..=8
    ///     2..=3       6..=7
    /// ```
    const NESTED: [(usize, usize); 5] = [(0, 9), (1, 4), (2, 3), (5, 8), (6, 7)];

    fn starts(folds: &Folds) -> Vec<usize> {
        folds.folded().iter().map(|fold| fold.start).collect()
    }

    #[test]
    fn levels_count_how_deep_a_range_lies() {
        let buffer = buffer(12);
        let folds = folds(&buffer, &NESTED);
        assert_eq!(levels(&folds.parents), [1, 2, 3, 2, 3]);
        assert_eq!(levels(&[]), Vec::<usize>::new());
    }

    #[test]
    fn folding_a_level_folds_each_range_of_it_and_nothing_else() {
        let buffer = buffer(12);
        let mut folds = folds(&buffer, &NESTED);
        assert!(folds.fold_level(2));
        assert_eq!(starts(&folds), [1, 5]);
        assert_eq!(hidden(&folds), [2, 3, 4, 6, 7, 8]);
        // The same level again changes nothing.
        assert!(!folds.fold_level(2));
        // Deeper than the document goes folds nothing.
        let mut other = self::folds(&buffer, &NESTED);
        assert!(!other.fold_level(4));
        assert!(!other.any_folded());
    }

    #[test]
    fn folding_a_level_opens_the_levels_around_it_and_keeps_those_below() {
        let buffer = buffer(12);
        let mut folds = folds(&buffer, &NESTED);
        folds.fold_level(2);
        folds.fold_level(3);
        // The level 2 ranges opened so that the level 3 ones show folded.
        assert_eq!(starts(&folds), [2, 6]);
        assert_eq!(hidden(&folds), [3, 7]);
        // Level 1 hides the rest, and the folds inside it stay for later.
        folds.fold_level(1);
        assert_eq!(starts(&folds), [0, 2, 6]);
        assert_eq!(hidden(&folds), (1..=9).collect::<Vec<_>>());
        folds.unfold_at(0);
        assert_eq!(hidden(&folds), [3, 7]);
    }

    #[test]
    fn folding_comments_leaves_other_folds_alone() {
        let buffer = buffer(12);
        let mut ranges: Vec<FoldRange> = [(0, 3), (5, 8)].map(|(a, b)| range(a, b)).to_vec();
        ranges[0].kind = FoldKind::Comment;
        let mut folds = Folds::default();
        folds.install(ranges, buffer.version(), &buffer, false);
        folds.fold_lines(&[6]);
        assert!(folds.fold_comments());
        assert_eq!(starts(&folds), [0, 5]);
        assert!(!folds.fold_comments());
    }

    #[test]
    fn folding_all_but_the_cursors_keeps_what_they_are_in_open() {
        let buffer = buffer(12);
        let mut folds = folds(&buffer, &NESTED);
        assert!(folds.fold_except(&[3]));
        // Line 3 is in 0..=9, 1..=4 and 2..=3; the other branch folds, its inner range too.
        assert_eq!(starts(&folds), [5, 6]);
        assert_eq!(hidden(&folds), [6, 7, 8]);
        // A cursor on the header line counts as inside, one outside every range folds all.
        assert!(folds.fold_except(&[5, 11]));
        assert_eq!(starts(&folds), [1, 2, 6]);
        assert!(folds.fold_except(&[11]));
        assert_eq!(starts(&folds), [0, 1, 2, 5, 6]);
        assert!(!folds.fold_except(&[11]));
    }

    #[test]
    fn folding_hides_the_lines_after_the_start_up_to_the_end() {
        let buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9), (4, 6), (12, 14)]);
        assert!(folds.fold_lines(&[5]));
        assert_eq!(hidden(&folds), [5, 6]);
        // The innermost range not folded yet is next: the one around it.
        assert!(folds.fold_lines(&[5]));
        assert_eq!(hidden(&folds), [3, 4, 5, 6, 7, 8, 9]);
        assert!(!folds.fold_lines(&[5]));
        assert!(folds.unfold_at(2));
        assert_eq!(hidden(&folds), [5, 6]);
        assert!(!folds.unfold_at(2));
    }

    #[test]
    fn saved_folds_return_without_ranges_and_skip_what_no_longer_fits() {
        let buffer = buffer(10);
        let mut folds = Folds::default();
        // The last line is 10, the empty one after the final line break.
        let saved = [(2, 5), (8, 30), (4, 4), (7, 6), (9, 10)];
        assert!(folds.restore(&buffer, &saved));
        assert_eq!(hidden(&folds), [3, 4, 5, 10]);
        assert!(!folds.restore(&buffer, &saved));
        // Ranges that arrive later take over the stretches they start.
        folds.install(vec![range(2, 6)], buffer.version(), &buffer, false);
        assert_eq!(hidden(&folds), [3, 4, 5, 6, 10]);
    }

    #[test]
    fn toggling_folds_a_range_and_unfolds_it() {
        let buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9)]);
        assert!(folds.toggle(2));
        assert!(folds.hidden().contains(5));
        assert!(folds.toggle(2));
        assert!(folds.hidden().is_empty());
        assert!(!folds.toggle(15));
    }

    #[test]
    fn fold_all_and_unfold_all_cover_every_level() {
        let buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9), (4, 6), (12, 14)]);
        folds.fold_all();
        assert_eq!(hidden(&folds), [3, 4, 5, 6, 7, 8, 9, 13, 14]);
        assert_eq!(folds.folded().len(), 3);
        // The inner fold survives the outer one being opened.
        assert!(folds.unfold_at(2));
        assert_eq!(hidden(&folds), [5, 6, 13, 14]);
        assert!(folds.unfold_all());
        assert!(!folds.unfold_all());
        assert!(folds.hidden().is_empty());
    }

    #[test]
    fn revealing_opens_the_folds_around_a_line_unless_kept() {
        let buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9), (4, 6)]);
        folds.fold_all();
        // The inner fold is kept: only the outer one hides line 3.
        assert!(folds.reveal(3, |fold| fold.start == 4));
        assert_eq!(hidden(&folds), [5, 6]);
        assert!(!folds.reveal(3, |_| false));
        assert!(folds.reveal(5, |_| false));
        assert!(folds.hidden().is_empty());
    }

    /// Rows that are the lines.
    struct Plain;

    impl crate::sticky::LineRows for Plain {
        fn end_of(&self, line: usize) -> usize {
            line + 1
        }

        fn line_at(&self, row: usize) -> usize {
            row
        }
    }

    fn pinned(folds: &Folds, scroll: f32) -> Vec<usize> {
        let pins = crate::sticky::pins_by_kind;
        folds.scopes().stack(&Plain, scroll, 5, pins).lines
    }

    #[test]
    fn the_scopes_around_a_line_follow_the_ranges_through_edits() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9), (4, 6), (12, 14)]);
        assert_eq!(pinned(&folds, 5.0), [2, 4]);
        assert_eq!(pinned(&folds, 8.0), [2]);
        edit(
            &mut buffer,
            0,
            0,
            "new
",
        );
        folds.sync(&buffer);
        assert_eq!(pinned(&folds, 6.0), [3, 5]);
        // A new range the server or the tree found nests as it sits.
        folds.install(
            vec![range(0, 15), range(3, 10), range(5, 7)],
            buffer.version(),
            &buffer,
            false,
        );
        assert_eq!(pinned(&folds, 5.0), [0, 3, 5]);
        folds.clear_ranges();
        assert_eq!(pinned(&folds, 5.0), Vec::<usize>::new());
    }

    #[test]
    fn edits_above_move_folds_and_ranges_along() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8), (12, 14)]);
        folds.fold_lines(&[6]);
        edit(&mut buffer, 0, 0, "new\n");
        folds.sync(&buffer);
        assert_eq!(hidden(&folds), [7, 8, 9]);
        assert_eq!(folds.range_at(6).map(|range| range.end), Some(9));
        assert_eq!(folds.range_at(13).map(|range| range.end), Some(15));
        // Deleting lines above moves them back.
        let end = at(&buffer, 3);
        edit(&mut buffer, 0, end, "");
        folds.sync(&buffer);
        assert_eq!(hidden(&folds), [4, 5, 6]);
    }

    #[test]
    fn editing_the_header_line_keeps_the_fold() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8)]);
        folds.fold_lines(&[5]);
        let end = at(&buffer, 5) + 4;
        edit(&mut buffer, end, end, "!!");
        folds.sync(&buffer);
        assert_eq!(hidden(&folds), [6, 7, 8]);
        // A line break at the end of the header goes in front of the hidden
        // lines and becomes part of the fold.
        let end = at(&buffer, 5) + 6 + 2;
        edit(&mut buffer, end, end, "\n");
        folds.sync(&buffer);
        assert_eq!(folds.folded_at(5), Some(Folded { start: 5, end: 9 }));
    }

    #[test]
    fn text_inserted_at_the_start_of_the_header_pushes_it_down() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8)]);
        folds.fold_lines(&[5]);
        let start = at(&buffer, 5);
        edit(&mut buffer, start, start, "a\nb\n");
        folds.sync(&buffer);
        assert_eq!(folds.folded_at(7), Some(Folded { start: 7, end: 10 }));
        assert!(folds.folded_at(5).is_none());
    }

    #[test]
    fn deleting_the_header_drops_the_fold() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8), (12, 14)]);
        folds.fold_all();
        // Lines 4 to 5 go, header included.
        let (from, to) = (at(&buffer, 4), at(&buffer, 6));
        edit(&mut buffer, from, to, "");
        folds.sync(&buffer);
        assert!(folds.folded().iter().all(|fold| fold.start != 5));
        // The other fold moved up two lines.
        assert_eq!(folds.folded_at(10), Some(Folded { start: 10, end: 12 }));
        assert_eq!(folds.range_at(10).map(|range| range.end), Some(12));
        assert!(folds.range_at(5).is_none());
    }

    #[test]
    fn deleting_what_a_fold_hides_closes_it() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8)]);
        folds.fold_lines(&[5]);
        // From the end of the header to the end of the last hidden line.
        let from = at(&buffer, 5) + 6;
        let to = at(&buffer, 9) - 1;
        edit(&mut buffer, from, to, "");
        folds.sync(&buffer);
        assert!(!folds.any_folded());
        assert!(folds.hidden().is_empty());
    }

    #[test]
    fn installed_ranges_move_to_the_current_text_and_folds_follow_them() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(5, 8)]);
        folds.fold_lines(&[5]);
        let stale = buffer.version();
        edit(&mut buffer, 0, 0, "new\n");
        // The ranges were computed before the edit.
        folds.install(vec![range(5, 10), range(15, 18)], stale, &buffer, true);
        assert!(folds.has_server_ranges());
        assert_eq!(folds.range_at(6).map(|range| range.end), Some(11));
        assert_eq!(folds.range_at(16).map(|range| range.end), Some(19));
        // The fold took the end of the range it starts with.
        assert_eq!(folds.folded_at(6), Some(Folded { start: 6, end: 11 }));
        folds.clear_ranges();
        assert!(!folds.has_server_ranges());
        assert!(folds.range_at(6).is_none());
        assert!(folds.any_folded());
    }

    #[test]
    fn installed_ranges_are_put_in_shape() {
        let buffer = buffer(20);
        let mut folds = Folds::default();
        folds.install(
            vec![
                range(9, 14),
                range(2, 8),
                range(5, 12),
                range(1, 1),
                range(18, 40),
            ],
            buffer.version(),
            &buffer,
            true,
        );
        // Sorted, without the one that crosses another, the empty one and
        // the one that ends past the text.
        let starts: Vec<_> = (0..20)
            .filter_map(|line| folds.range_at(line))
            .map(|r| (r.start, r.end))
            .collect();
        assert_eq!(starts, [(2, 8), (9, 14)]);
    }

    #[test]
    fn ranges_for_a_text_that_is_gone_are_ignored() {
        let mut buffer = buffer(5);
        let mut folds = folds(&buffer, &[(1, 3)]);
        let stale = buffer.version();
        assert!(buffer.replace_with(Buffer::new("x\n")));
        folds.install(vec![range(0, 2)], stale, &buffer, false);
        assert!(folds.range_at(0).is_none());
    }

    #[test]
    fn mapping_lines_through_a_change() {
        let mut buffer = buffer(10);
        let version = buffer.version();
        // Replace the end of line 2 and the start of line 4 with "\n\n\n".
        let (from, to) = (at(&buffer, 2) + 3, at(&buffer, 4) + 3);
        edit(&mut buffer, from, to, "\n\n\n");
        let change = buffer.changes_since(version).expect("logged")[0];
        // Lines 2..=4 become 2..=5.
        assert_eq!(map_lines(0, 1, &change), Some((0, 1)));
        assert_eq!(map_lines(1, 7, &change), Some((1, 8)));
        assert_eq!(map_lines(2, 6, &change), Some((2, 7)));
        // A header inside the replaced lines is gone.
        assert_eq!(map_lines(3, 6, &change), None);
        assert_eq!(map_lines(6, 8, &change), Some((7, 9)));
        // An end inside them lands inside the new text.
        assert_eq!(map_lines(0, 3, &change), Some((0, 3)));
        assert_eq!(map_lines(0, 4, &change), Some((0, 5)));
        // Nothing left to hide.
        assert_eq!(map_lines(2, 2, &change), None);
    }

    /// What `map_all` replaced: every change that moves lines, in turn.
    fn map_one_at_a_time(items: &[(usize, usize)], changes: &[TextChange]) -> Vec<(usize, usize)> {
        let mut items = items.to_vec();
        for change in changes.iter().filter(|change| moves_lines(change)) {
            items.retain_mut(|(start, end)| {
                map_lines(*start, *end, change).is_some_and(|(new_start, new_end)| {
                    (*start, *end) = (new_start, new_end);
                    true
                })
            });
        }
        items
    }

    #[test]
    fn lines_follow_random_edits_as_they_did_one_change_at_a_time() {
        let mut rng = Rng::new(0xf01d);
        for _ in 0..300 {
            let lines = 3 + rng.below(40);
            let mut buffer = Buffer::new(&numbered_lines(lines));
            let version = buffer.version();
            let last = buffer.line_count() - 1;
            let versions = 1 + rng.below(4);
            random_edits(&mut rng, &mut buffer, versions);
            let changes = buffer.changes_since(version).expect("logged");
            let mut items: Vec<(usize, usize)> = (0..=rng.below(30))
                .map(|_| {
                    let start = rng.below(last);
                    (start, start + 1 + rng.below(last - start))
                })
                .collect();
            items.sort_unstable();
            let mut mapped = items.clone();
            map_all(
                &mut mapped,
                &changes,
                |&item| item,
                |item, start, end| {
                    *item = (start, end);
                },
            );
            assert_eq!(
                mapped,
                map_one_at_a_time(&items, &changes),
                "{items:?} through {changes:?}"
            );
        }
    }

    #[test]
    fn edits_inside_a_line_leave_the_folds_alone() {
        let mut buffer = buffer(20);
        let mut folds = folds(&buffer, &[(2, 9), (4, 6)]);
        folds.fold_lines(&[5]);
        // A character at the start of three lines, then a line break in
        // front of line 7, which the earlier edits do not disturb.
        let starts = [at(&buffer, 1), at(&buffer, 5), at(&buffer, 8)];
        buffer
            .edit(starts.map(|offset| Edit {
                range: offset..offset,
                text: "x".to_owned(),
            }))
            .expect("valid edit");
        folds.sync(&buffer);
        assert_eq!(hidden(&folds), [5, 6]);
        assert_eq!(folds.range_at(2).map(|range| range.end), Some(9));

        let offset = at(&buffer, 7);
        edit(
            &mut buffer,
            offset,
            offset,
            "
",
        );
        folds.sync(&buffer);
        assert_eq!(hidden(&folds), [5, 6]);
        assert_eq!(folds.range_at(2).map(|range| range.end), Some(10));
        assert_eq!(folds.range_at(4).map(|range| range.end), Some(6));
    }

    #[test]
    fn a_text_that_cannot_be_followed_clears_everything() {
        let mut buffer = buffer(10);
        let mut folds = folds(&buffer, &[(2, 5)]);
        folds.fold_lines(&[2]);
        assert!(buffer.replace_with(Buffer::new("a\nb\nc\n")));
        folds.sync(&buffer);
        assert!(!folds.any_folded());
        assert!(folds.range_at(2).is_none());
    }
}
