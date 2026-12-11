//! Foldable line ranges: taken from the syntax tree or from indentation, and
//! the rules that make ranges from any source consistent.

use std::cmp::Reverse;

use ropey::{Rope, RopeSlice};
use tree_sitter::{self as ts, StreamingIterator};

use crate::{query::FoldQuery, syntax::RopeText};

/// What the lines of a [`FoldRange`] hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FoldKind {
    /// A comment or a run of them.
    Comment,
    /// A run of imports.
    Imports,
    /// A region the author marked.
    Region,
    /// Anything else, such as a block or a function.
    #[default]
    Other,
}

/// Lines `start..=end` (counted from 0) that fold into line `start`: folding
/// hides every line after `start` up to and including `end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    /// The line that stays visible.
    pub start: usize,
    /// The last hidden line.
    pub end: usize,
    /// What the range holds.
    pub kind: FoldKind,
}

/// Brings `ranges` from any source into the shape the editor expects: sorted
/// by start, one range per start line, properly nested, within `line_count`
/// lines, and without trailing blank lines (`blank` tells which lines are).
///
/// A range that would hide a line another range starts on stops short of it,
/// so `} else {` stays visible as the header of the range it opens.
pub fn normalize(
    ranges: Vec<FoldRange>,
    line_count: usize,
    blank: impl Fn(usize) -> bool,
) -> Vec<FoldRange> {
    let mut ranges: Vec<FoldRange> = ranges
        .into_iter()
        .filter(|range| range.start < range.end && range.end < line_count)
        .collect();
    for range in &mut ranges {
        while range.end > range.start && blank(range.end) {
            range.end -= 1;
        }
    }
    let mut starts: Vec<usize> = ranges.iter().map(|range| range.start).collect();
    starts.sort_unstable();
    starts.dedup();
    for range in &mut ranges {
        while range.end > range.start && starts.binary_search(&range.end).is_ok() {
            range.end -= 1;
        }
    }
    ranges.retain(|range| range.start < range.end);
    ranges.sort_by_key(|range| (range.start, Reverse(range.end)));

    let mut out: Vec<FoldRange> = Vec::with_capacity(ranges.len());
    // Ends of the ranges around the one being looked at, innermost last.
    let mut open: Vec<usize> = Vec::new();
    for range in ranges {
        if out.last().is_some_and(|last| last.start == range.start) {
            continue;
        }
        while open.last().is_some_and(|end| *end < range.start) {
            open.pop();
        }
        if open.last().is_some_and(|end| range.end > *end) {
            continue;
        }
        open.push(range.end);
        out.push(range);
    }
    out
}

/// Ranges from the indentation of `rope`: a line folds with the more
/// indented lines that follow it, blank lines between them included.
pub fn from_indentation(rope: &Rope, tab_width: usize) -> Vec<FoldRange> {
    let tab_width = tab_width.max(1);
    let mut found = Vec::new();
    // Lines whose range is still open, with their indentation.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    for (line, text) in rope.lines().enumerate() {
        let Some(indent) = indentation(text, tab_width) else {
            continue;
        };
        while let Some(&(start, level)) = open.last() {
            if level < indent {
                break;
            }
            open.pop();
            if last > start {
                found.push(range(start, last, FoldKind::Other));
            }
        }
        open.push((line, indent));
        last = line;
    }
    while let Some((start, _)) = open.pop() {
        if last > start {
            found.push(range(start, last, FoldKind::Other));
        }
    }
    normalize(found, rope.len_lines(), |line| is_blank(rope.line(line)))
}

fn range(start: usize, end: usize, kind: FoldKind) -> FoldRange {
    FoldRange { start, end, kind }
}

/// Display width of the leading whitespace of `line`, or `None` when the line
/// is blank.
pub(crate) fn indentation(line: RopeSlice<'_>, tab_width: usize) -> Option<usize> {
    let mut column = 0;
    for ch in line.chars() {
        match ch {
            ' ' => column += 1,
            '\t' => column += tab_width - column % tab_width,
            ch if ch.is_whitespace() => {}
            _ => return Some(column),
        }
    }
    None
}

fn is_blank(line: RopeSlice<'_>) -> bool {
    line.chars().all(char::is_whitespace)
}

/// Kinds of nodes that are the body of the construct before them rather than
/// a construct of their own. Indentation-structured grammars start them on the
/// first line of the body, which must not get a fold of its own; a document
/// holds its content the same way.
const BODIES: &[&str] = &[
    "stream",
    "document",
    "block",
    "block_node",
    "block_mapping",
    "block_sequence",
    "suite",
    "decorated_definition",
];

/// Kinds of the parts that continue a statement on a line of their own.
const CONTINUATIONS: &[&str] = &[
    "else",
    "else_clause",
    "else_statement",
    "elif_clause",
    "elseif_statement",
    "except_clause",
    "except_group_clause",
    "catch_clause",
    "finally_clause",
];

/// Kinds of statements that import something.
fn is_import(kind: &str) -> bool {
    kind.starts_with("import") || matches!(kind, "use_declaration" | "preproc_include")
}

fn is_comment(kind: &str) -> bool {
    kind.contains("comment") || kind == "Comment"
}

/// Kinds of nodes that span lines without being a scope. In XML the start
/// tag wraps its attributes onto lines of its own, and the text between tags
/// runs over the line breaks, but a person folds the element they belong to.
const NOT_SCOPES: &[&str] = &["STag", "content", "CharData"];

/// Ranges from the nodes of `tree` that span lines, and from runs of comment
/// or import lines. `rope` is the text the tree was parsed from.
pub(crate) fn from_tree(tree: &ts::Tree, rope: &Rope) -> Vec<FoldRange> {
    let mut found = Vec::new();
    let mut cursor = tree.walk();
    // The nodes still to read, each with its parent, which a node cannot be asked for without
    // walking down to it from the root.
    let mut pending = vec![(tree.root_node(), None)];
    while let Some((node, parent)) = pending.pop() {
        let children: Vec<ts::Node<'_>> = node.children(&mut cursor).collect();
        runs(&children, rope, &mut found);
        let (start, end) = rows(node);
        if parent.is_some()
            && !NOT_SCOPES.contains(&node.kind())
            && !is_body(node, parent, start, rope)
        {
            // A node stops where its first `else`, `catch` or the like
            // begins, which opens a range of its own.
            let end = children
                .iter()
                .map(|child| rows(*child).0)
                .zip(&children)
                .find(|(first, child)| *first > start && CONTINUATIONS.contains(&child.kind()))
                .map_or(end, |(first, _)| end.min(first - 1));
            found.push(range(start, end, node_kind(node.kind())));
        }
        pending.extend(
            children
                .into_iter()
                .filter(|child| {
                    let (start, end) = rows(*child);
                    start != end
                })
                .map(|child| (child, Some(node))),
        );
    }
    // Of the nodes that open on one line, the one that closes first is the
    // block the line opens; the rest also take in what follows it.
    found.sort_by_key(|range| (range.start, range.end));
    found.dedup_by_key(|range| range.start);
    normalize(found, rope.len_lines(), |line| is_blank(rope.line(line)))
}

/// Ranges from the nodes `query` captures: each one that spans lines folds,
/// and so do runs of comment or import captures on consecutive lines, which a
/// query can only select one line at a time.
pub(crate) fn from_query(query: &FoldQuery, tree: &ts::Tree, rope: &Rope) -> Vec<FoldRange> {
    let mut found = Vec::new();
    // The captures that fill one line each, by kind, to be joined into runs.
    let mut lines: Vec<(FoldKind, usize)> = Vec::new();
    let mut cursor = ts::QueryCursor::new();
    let mut captures = cursor.captures(&query.query, tree.root_node(), RopeText(rope));
    while let Some((matched, index)) = captures.next() {
        let capture = matched.captures()[*index];
        let Some(kind) = query.kinds[capture.index as usize] else {
            continue;
        };
        let (start, end) = rows(capture.node);
        if start != end {
            found.push(range(start, end, kind));
        } else if matches!(kind, FoldKind::Comment | FoldKind::Imports)
            && starts_line(rope, capture.node)
        {
            lines.push((kind, start));
        }
    }
    lines.sort_unstable_by_key(|(_, line)| *line);
    lines.dedup();
    let mut run: Option<(FoldKind, usize, usize)> = None;
    for (kind, line) in lines {
        run = match run {
            Some((was, first, last)) if was == kind && line == last + 1 => Some((was, first, line)),
            finished => {
                if let Some((was, first, last)) = finished.filter(|(_, first, last)| last > first) {
                    found.push(range(first, last, was));
                }
                Some((kind, line, line))
            }
        };
    }
    if let Some((kind, first, last)) = run.filter(|(_, first, last)| last > first) {
        found.push(range(first, last, kind));
    }
    // Of the ranges that open on one line, the one that closes first is the
    // block the line opens, as for the ranges of the tree.
    found.sort_by_key(|range| (range.start, range.end));
    found.dedup_by_key(|range| range.start);
    normalize(found, rope.len_lines(), |line| is_blank(rope.line(line)))
}

fn node_kind(kind: &str) -> FoldKind {
    if is_comment(kind) {
        FoldKind::Comment
    } else if is_import(kind) {
        FoldKind::Imports
    } else {
        FoldKind::Other
    }
}

/// First and last line of `node`; a node that ends at the start of a line
/// does not include it.
fn rows(node: ts::Node<'_>) -> (usize, usize) {
    let (start, end) = (node.start_position(), node.end_position());
    let last = if end.column == 0 && end.row > start.row {
        end.row - 1
    } else {
        end.row
    };
    (start.row, last)
}

/// Whether `node`, which starts on line `start`, is a body that begins on
/// its own line under the line of its parent, or that is the very text of a
/// parent that is one itself: in YAML the mapping of a document or of a key
/// starts where its wrapper does, and holds the entry on that line as well.
fn is_body(node: ts::Node<'_>, parent: Option<ts::Node<'_>>, start: usize, rope: &Rope) -> bool {
    BODIES.contains(&node.kind())
        && parent.is_some_and(|parent| {
            parent.start_position().row < start || BODIES.contains(&parent.kind())
        })
        && starts_line(rope, node)
}

/// Whether only whitespace comes before `node` on its first line.
pub(crate) fn starts_line(rope: &Rope, node: ts::Node<'_>) -> bool {
    let at = node.start_position();
    let line = rope.line(at.row);
    let column = at.column.min(line.len_bytes());
    line.byte_slice(..column).chars().all(char::is_whitespace)
}

/// Adds the ranges of runs of consecutive comment lines and import lines
/// among sibling nodes.
fn runs(siblings: &[ts::Node<'_>], rope: &Rope, out: &mut Vec<FoldRange>) {
    // The kind and lines of the run being built.
    let mut run: Option<(FoldKind, usize, usize)> = None;
    for node in siblings {
        let (start, end) = rows(*node);
        let kind = node.kind();
        let class = if start != end {
            None
        } else if is_comment(kind) && starts_line(rope, *node) {
            Some(FoldKind::Comment)
        } else if is_import(kind) {
            Some(FoldKind::Imports)
        } else {
            None
        };
        run = match (run, class) {
            (Some((was, first, last)), Some(class)) if was == class && start <= last + 1 => {
                Some((was, first, start.max(last)))
            }
            (finished, class) => {
                if let Some((was, first, last)) = finished.filter(|(_, first, last)| last > first) {
                    out.push(range(first, last, was));
                }
                class.map(|class| (class, start, end))
            }
        };
    }
    if let Some((kind, first, last)) = run.filter(|(_, first, last)| last > first) {
        out.push(range(first, last, kind));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use crate::{LanguageRegistry, Syntax};

    use super::*;

    const NONE: [(usize, usize); 0] = [];

    fn fold(start: usize, end: usize) -> FoldRange {
        range(start, end, FoldKind::Other)
    }

    fn tree_ranges(language: &str, text: &str) -> Vec<(usize, usize)> {
        let language = LanguageRegistry::new().by_name(language).expect("bundled");
        let rope = Rope::from_str(text);
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parse");
        syntax
            .fold_ranges(&rope)
            .iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    fn indent_ranges(text: &str) -> Vec<(usize, usize)> {
        from_indentation(&Rope::from_str(text), 4)
            .iter()
            .map(|range| (range.start, range.end))
            .collect()
    }

    #[test]
    fn normalizing_sorts_nests_and_drops_what_does_not_fit() {
        let out = normalize(
            vec![
                fold(5, 8),
                fold(0, 9),
                fold(2, 3),
                // Crosses the range it starts in.
                fold(4, 12),
                // Past the end of the text.
                fold(7, 40),
                // Not folding anything.
                fold(1, 1),
                fold(6, 3),
            ],
            10,
            |_| false,
        );
        let pairs: Vec<_> = out.iter().map(|range| (range.start, range.end)).collect();
        assert_eq!(pairs, [(0, 9), (2, 3), (5, 8)]);
    }

    #[test]
    fn one_range_stays_per_start_line_the_outermost() {
        let out = normalize(vec![fold(1, 4), fold(1, 8), fold(1, 6)], 10, |_| false);
        assert_eq!(out, [fold(1, 8)]);
    }

    #[test]
    fn trailing_blank_lines_are_not_folded() {
        let out = normalize(vec![fold(0, 4)], 6, |line| line >= 3);
        assert_eq!(out, [fold(0, 2)]);
        // Nothing left to hide.
        assert_eq!(normalize(vec![fold(0, 2)], 6, |line| line >= 1), []);
    }

    #[test]
    fn a_range_stops_before_the_line_another_one_starts_on() {
        // `} else {` closes the first range and opens the second.
        let out = normalize(vec![fold(0, 4), fold(4, 8)], 10, |_| false);
        assert_eq!(out, [fold(0, 3), fold(4, 8)]);
        // Ranges inside follow their parent.
        let out = normalize(vec![fold(0, 4), fold(1, 4), fold(4, 6)], 10, |_| false);
        assert_eq!(out, [fold(0, 3), fold(1, 3), fold(4, 6)]);
    }

    #[test]
    fn indentation_folds_a_line_with_the_deeper_lines_after_it() {
        let text = "a\n    b\n        c\n    d\ne\n";
        assert_eq!(indent_ranges(text), [(0, 3), (1, 2)]);
    }

    #[test]
    fn indentation_ranges_end_at_the_last_line_with_text() {
        // Blank lines inside the block count; those after it do not.
        let text = "a\n    b\n\n    c\n\n\ne\n";
        assert_eq!(indent_ranges(text), [(0, 3)]);
        assert_eq!(indent_ranges("a\nb\nc\n"), NONE);
        assert_eq!(indent_ranges(""), NONE);
    }

    #[test]
    fn indentation_counts_tabs_by_the_tab_width() {
        assert_eq!(indent_ranges("a\n\tb\n\t\tc\nd"), [(0, 2), (1, 2)]);
        // A block that runs to the end of the text.
        assert_eq!(indent_ranges("a\n  b\n  c"), [(0, 2)]);
    }

    #[test]
    fn rust_blocks_fold_from_their_opening_line() {
        let text = "\
fn main() {
    let x = 1;
    if x > 0 {
        println!();
    } else {
        other();
    }
}

struct S {
    a: u32,
}
";
        assert_eq!(tree_ranges("Rust", text), [(0, 7), (2, 3), (4, 6), (9, 11)]);
    }

    #[test]
    fn rust_doc_comments_and_uses_fold_as_runs() {
        let text = "\
use std::io;
use std::fs;
use std::path::Path;

/// One.
/// Two.
fn f() {
    // note
    // more
    body();
}
";
        let language = LanguageRegistry::new().by_name("Rust").expect("bundled");
        let rope = Rope::from_str(text);
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parse");
        let ranges = syntax.fold_ranges(&rope);
        let of = |kind| {
            ranges
                .iter()
                .filter(|range| range.kind == kind)
                .map(|range| (range.start, range.end))
                .collect::<Vec<_>>()
        };
        assert_eq!(of(FoldKind::Imports), [(0, 2)]);
        assert_eq!(of(FoldKind::Comment), [(4, 5), (7, 8)]);
        assert_eq!(of(FoldKind::Other), [(6, 10)]);
    }

    #[test]
    fn java_classes_methods_imports_and_catches_fold() {
        let text = "import java.util.List;
import java.util.Map;

class A {
    void f() {
        try {
            run();
        } catch (Exception e) {
            log(e);
        }
    }
}
";
        assert_eq!(
            tree_ranges("Java", text),
            [(0, 1), (3, 11), (4, 10), (5, 6), (7, 9)]
        );
    }

    #[test]
    fn kotlin_classes_functions_imports_and_catches_fold() {
        let text = "import a.B
import a.C

class A {
    fun f() {
        try {
            run()
        } catch (e: Exception) {
            log(e)
        }
    }
}
";
        assert_eq!(
            tree_ranges("Kotlin", text),
            [(0, 1), (3, 11), (4, 10), (5, 6), (7, 9)]
        );
    }

    #[test]
    fn luau_functions_branches_loops_tables_and_types_fold() {
        let text = "\
local function f(a: number)
    if a > 1 then
        run()
    elseif a > 0 then
        log()
    else
        stop()
    end
    for i = 1, a do
        work(i)
    end
    return {
        a = 1,
        b = 2,
    }
end

type Point = {
    x: number,
    y: number,
}
";
        // Each branch of the `if` folds on its own, so `elseif` and `else`
        // stay visible as the headers they are.
        assert_eq!(
            tree_ranges("Luau", text),
            [(0, 15), (1, 2), (3, 4), (5, 6), (8, 10), (11, 14), (17, 20)]
        );
    }

    #[test]
    fn python_bodies_fold_under_their_header() {
        let text = "\
def f(a):
    if a:
        x = 1
        y = 2
    else:
        z = 3
    return a

class C:
    def m(self):
        pass
";
        // The body of `f` and of `if` start on their own lines and must not
        // fold from there.
        assert_eq!(
            tree_ranges("Python", text),
            [(0, 6), (1, 3), (4, 5), (8, 10), (9, 10)]
        );
    }

    #[test]
    fn yaml_folds_the_entries_and_not_the_mappings_around_them() {
        let text = "\
---
lockfileVersion: '9.0'

settings:
  autoInstallPeers: true
  excludeLinksFromLockfile: false

snapshots:

  pnpm@12.18.0:
    optionalDependencies:
      '@pnpm/exe.linux': 12.18.0
      '@pnpm/exe.win': 12.18.0

  other@1.0.0:
    dependencies:
      a: 1
";
        // Neither the document nor the mapping that holds the first entry is
        // a scope: that mapping starts on the line of `lockfileVersion` and
        // of `autoInstallPeers`, which are one line each.
        assert_eq!(
            tree_ranges("YAML", text),
            [(3, 5), (7, 16), (9, 12), (10, 12), (14, 16), (15, 16)]
        );
    }

    #[test]
    fn yaml_sequences_fold_from_their_items() {
        let text = "items:\n  - name: a\n    size: 1\n  - name: b\n    size: 2\n";
        assert_eq!(tree_ranges("YAML", text), [(0, 4), (1, 2), (3, 4)]);
    }

    #[test]
    fn json_objects_and_arrays_fold() {
        let text = "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {\n    \"c\": 1\n  }\n}\n";
        assert_eq!(tree_ranges("JSON", text), [(0, 8), (1, 4), (5, 7)]);
    }

    #[test]
    fn xml_elements_comments_and_cdata_fold_from_their_opening_line() {
        let text = "<Project Sdk=\"X\">
  <!-- a
       b -->
  <PropertyGroup
      Condition=\"c\">
    <A>1</A>
  </PropertyGroup>
  <![CDATA[
    raw
  ]]>
</Project>
";
        // The wrapped start tag does not fold apart from its element.
        assert_eq!(tree_ranges("XML", text), [(0, 10), (1, 2), (3, 6), (7, 9)]);
    }

    #[test]
    fn single_line_documents_have_no_ranges() {
        assert_eq!(tree_ranges("Rust", "fn main() {}\n"), NONE);
        assert_eq!(tree_ranges("Rust", ""), NONE);
    }

    /// Prints how long the ranges of a large file take; run with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "timing report"]
    fn timing_of_a_large_file() {
        let item = "/// Adds one.\nfn f(a: u32) -> u32 {\n    if a > 1 {\n        // note\n        a + 1\n    } else {\n        a\n    }\n}\n\n";
        let text = item.repeat(10_000);
        let rope = Rope::from_str(&text);
        let language = LanguageRegistry::new().by_name("Rust").expect("bundled");
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parse");
        let start = std::time::Instant::now();
        let ranges = syntax.fold_ranges(&rope);
        println!(
            "{} lines: {} tree ranges in {:?}",
            rope.len_lines(),
            ranges.len(),
            start.elapsed()
        );
        let start = std::time::Instant::now();
        let ranges = from_indentation(&rope, 4);
        println!(
            "{} indentation ranges in {:?}",
            ranges.len(),
            start.elapsed()
        );
    }
}
