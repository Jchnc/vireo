//! Parsing a document and reading highlights from the tree.

use std::{
    cell::RefCell,
    ops::{ControlFlow, Range},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use regex::Regex;
use ropey::{Rope, iter::Chunks};
use tree_sitter::{self as ts, StreamingIterator};
use vireo_editor_core::TextChange;

use crate::{
    docs::{self, Documentation},
    expand,
    folds::{self, FoldRange},
    highlight::{HighlightSpan, RawSpan, flatten},
    indents,
    language::Language,
    outline::{self, OutlineItem},
    query::{InjectionQuery, narrowed},
    runnables::{self, Runnable},
    wasm,
};

/// Largest text that is parsed, in bytes. Beyond it [`Syntax::parse`]
/// returns `None` and the file is shown unhighlighted.
///
/// A tree takes about forty times the text it stands for (a Rust file of 7.6 MB
/// held 300 MB of nodes), so this is also what a document may cost in memory:
/// about 170 MB, held for as long as the document is open. The text of larger
/// files is nearly always generated or data, which is not worth that.
pub const MAX_PARSE_BYTES: usize = 4 * 1024 * 1024;

/// Injections nest this deep at most: Markdown, its inline layer, an HTML tag.
const MAX_INJECTION_DEPTH: u8 = 2;

/// Bound on the layers of one document, so a huge Markdown file cannot make
/// every keystroke reparse thousands of paragraphs.
const MAX_LAYERS: usize = 2048;

thread_local! {
    static PARSER: RefCell<ts::Parser> = RefCell::new(ts::Parser::new());
    static CURSOR: RefCell<ts::QueryCursor> = RefCell::new(ts::QueryCursor::new());
}

/// A parsed document. Cheap to clone: tree-sitter trees are refcounted.
#[derive(Clone)]
pub struct Syntax {
    language: Arc<Language>,
    tree: ts::Tree,
    layers: Arc<[Layer]>,
    changed: Option<Arc<[Range<usize>]>>,
}

/// A region of the document parsed with another grammar.
struct Layer {
    language: Arc<Language>,
    tree: ts::Tree,
    depth: u8,
    bounds: Range<usize>,
}

impl Syntax {
    /// Parses `rope` from scratch, or incrementally when `previous` is given
    /// together with the changes that turned the previous text into `rope`.
    ///
    /// The changes must be those of the buffer, in order, each relative to
    /// the text left by the one before. A `previous` of another language is
    /// ignored.
    ///
    /// Returns `None` when `cancel` was set while parsing, or when the text
    /// is longer than [`MAX_PARSE_BYTES`].
    pub fn parse(
        language: Arc<Language>,
        rope: &Rope,
        previous: Option<(&Syntax, &[TextChange])>,
        cancel: &AtomicBool,
    ) -> Option<Syntax> {
        if rope.len_bytes() > MAX_PARSE_BYTES || cancel.load(Ordering::Relaxed) {
            return None;
        }
        let edited = previous
            .filter(|(prev, _)| prev.language.same_language(&language))
            .map(|(prev, changes)| {
                let mut tree = prev.tree.clone();
                for change in changes {
                    tree.edit(&input_edit(change));
                }
                // Layers are parsed anew every time, so what they color is not known to
                // have stayed.
                (tree, prev.layers.is_empty(), changes)
            });
        let tree = run_parser(
            &language,
            rope,
            &[],
            edited.as_ref().map(|(tree, ..)| tree),
            cancel,
        )?;

        let mut layers = Vec::new();
        collect_layers(&language, &tree, rope, 1, cancel, &mut layers)?;
        let changed: Option<Arc<[Range<usize>]>> = edited
            .filter(|(_, plain, _)| *plain && layers.is_empty())
            .map(|(old, _, changes)| {
                // The tree reports where its structure changed, which an identifier that
                // was only written otherwise does not; the text of a token can color it.
                let mut ranges: Vec<Range<usize>> = old
                    .changed_ranges(&tree)
                    .map(|range| range.start_byte..range.end_byte)
                    .collect();
                ranges.extend(edited_ranges(changes));
                ranges.into()
            });
        Some(Syntax {
            language,
            tree,
            layers: layers.into(),
            changed,
        })
    }

    /// Where the tree differs from the one it replaced, in bytes of the text
    /// it was parsed from: what outside them is colored as before. `None`
    /// when that is not known, as for a first parse or a document with
    /// injected languages.
    pub fn changed_ranges(&self) -> Option<&[Range<usize>]> {
        self.changed.as_deref()
    }

    /// The language this document was parsed as.
    pub fn language(&self) -> &Arc<Language> {
        &self.language
    }

    /// Highlight spans inside `range` (byte offsets), sorted by start and
    /// not overlapping.
    ///
    /// `rope` must be the text this syntax was parsed from. Where captures
    /// nest, the innermost wins: a string inside an attribute is a string.
    pub fn highlights(&self, rope: &Rope, range: Range<usize>) -> Vec<HighlightSpan> {
        let end = range.end.min(rope.len_bytes());
        let range = range.start.min(end)..end;
        if range.is_empty() {
            return Vec::new();
        }

        let mut raw = Vec::new();
        CURSOR.with_borrow_mut(|cursor| {
            capture_layer(
                cursor,
                &self.language,
                &self.tree,
                0,
                rope,
                &range,
                &mut raw,
            );
            for layer in self.layers.iter() {
                if layer.bounds.start < range.end && range.start < layer.bounds.end {
                    capture_layer(
                        cursor,
                        &layer.language,
                        &layer.tree,
                        layer.depth,
                        rope,
                        &range,
                        &mut raw,
                    );
                }
            }
        });
        flatten(&mut raw)
    }

    /// The smallest range of the syntax that holds `range` and is larger than
    /// it, or `None` once `range` is as large as the document. Growing again and
    /// again goes from a word to what is around it, one step of the syntax at a
    /// time. `rope` must be the text this syntax was parsed from.
    pub fn grow_range(&self, rope: &Rope, range: Range<usize>) -> Option<Range<usize>> {
        let end = range.end.min(rope.len_bytes());
        let range = range.start.min(end)..end;
        let layers = self
            .layers
            .iter()
            .filter(|layer| layer.bounds.start <= range.start && range.end <= layer.bounds.end)
            .map(|layer| &layer.tree);
        std::iter::once(&self.tree)
            .chain(layers)
            .filter_map(|tree| expand::grow(tree.root_node(), rope, &range))
            .min_by_key(Range::len)
    }

    /// The lines that can fold, from the nodes of the tree that span lines and
    /// from runs of comments and imports. `rope` must be the text this syntax
    /// was parsed from.
    pub fn fold_ranges(&self, rope: &Rope) -> Vec<FoldRange> {
        match self.language.fold_query() {
            Ok(Some(query)) => folds::from_query(query, &self.tree, rope),
            _ => folds::from_tree(&self.tree, rope),
        }
    }

    /// The items of the file the language's outline query selects, in the order
    /// they appear, each after the item that holds it; empty when the language
    /// has no such query. `rope` must be the text this syntax was parsed from.
    pub fn outline(&self, rope: &Rope) -> Vec<OutlineItem> {
        match self.language.outline_query() {
            Ok(Some(query)) => outline::items(query, &self.tree, rope),
            _ => Vec::new(),
        }
    }

    /// The column, counted in spaces, that a line starting at `offset` is
    /// indented to according to the language's indent query, or `None` when it
    /// has none or the text there is not inside anything that indents. The tab
    /// stops are `tab_width` wide. `rope` must be the text this syntax was
    /// parsed from.
    pub fn indent_column(&self, rope: &Rope, offset: usize, tab_width: usize) -> Option<usize> {
        let query = self.language.indent_query().ok()??;
        indents::column(query, &self.tree, rope, offset, tab_width)
    }

    /// The programs, tests and groups of tests the file declares, in file
    /// order. `rope` must be the text this syntax was parsed from.
    pub fn runnables(&self, rope: &Rope) -> Vec<Runnable> {
        runnables::scanned(self.language.name(), rope)
            .unwrap_or_else(|| runnables::find(self.language.name(), self.tree.root_node(), rope))
    }

    /// The documentation of the declaration at `offset`, or of the definition
    /// in this file of the identifier there: the declaration up to its body
    /// and the comment above it as Markdown. `rope` must be the text this
    /// syntax was parsed from.
    pub fn documentation_at(&self, rope: &Rope, offset: usize) -> Option<Documentation> {
        docs::documentation_at(&self.tree, rope, self.language.name(), offset)
    }

    /// Where `name` is defined in this file, as seen from `near`: the start
    /// of the name in its declaration. `rope` must be the text this syntax
    /// was parsed from.
    pub fn definition_of(&self, rope: &Rope, name: &str, near: usize) -> Option<usize> {
        docs::definition_of(&self.tree, rope, name, near)
    }

    #[cfg(test)]
    pub(crate) fn root_sexp(&self) -> String {
        self.tree.root_node().to_sexp()
    }

    #[cfg(test)]
    pub(crate) fn layer_count(&self) -> usize {
        self.layers.len()
    }
}

fn capture_layer(
    cursor: &mut ts::QueryCursor,
    language: &Language,
    tree: &ts::Tree,
    depth: u8,
    rope: &Rope,
    range: &Range<usize>,
    raw: &mut Vec<RawSpan>,
) {
    // A query that failed to compile was reported once when it was built.
    let Ok(Some(compiled)) = language.highlight_query() else {
        return;
    };
    cursor.set_byte_range(range.clone());
    let mut captures = cursor.captures(&compiled.query, tree.root_node(), RopeText(rope));
    while let Some((found, index)) = captures.next() {
        let capture = found.captures()[*index];
        let Some(class) = compiled.roles[capture.index as usize] else {
            continue;
        };
        let mut covered = capture.node.byte_range();
        if let Some(narrowing) = &compiled.narrowings[found.pattern_index] {
            let text = rope.byte_slice(covered.clone()).to_string();
            let Some(part) = narrowed(narrowing, &text) else {
                continue;
            };
            covered = covered.start + part.start..covered.start + part.end;
        }
        let start = covered.start.max(range.start);
        let end = covered.end.min(range.end);
        if start < end {
            raw.push(RawSpan {
                start,
                end,
                role: class,
                depth,
                pattern: found.pattern_index,
            });
        }
    }
}

/// Parses `rope` with `language`, restricted to `ranges` when not empty. A grammar built to
/// WebAssembly runs on a parser from a small pool that is shared by the threads, so that no
/// more instances of it exist than parses run at once; any other grammar runs on the thread's
/// own parser. Returns `None` when cancelled, and when the language has no grammar that loads.
fn run_parser(
    language: &Language,
    rope: &Rope,
    ranges: &[ts::Range],
    old_tree: Option<&ts::Tree>,
    cancel: &AtomicBool,
) -> Option<ts::Tree> {
    let grammar = language.grammar()?;
    let parse = |parser: &mut ts::Parser| parse_on(parser, grammar, rope, ranges, old_tree, cancel);
    if language.is_wasm() {
        wasm::with_parser(parse)
            .inspect_err(|error| tracing::error!(%error, "no WebAssembly runtime for a parser"))
            .ok()?
    } else {
        PARSER.with_borrow_mut(parse)
    }
}

fn parse_on(
    parser: &mut ts::Parser,
    grammar: &ts::Language,
    rope: &Rope,
    ranges: &[ts::Range],
    old_tree: Option<&ts::Tree>,
    cancel: &AtomicBool,
) -> Option<ts::Tree> {
    if let Err(error) = parser.set_language(grammar) {
        tracing::error!(%error, "grammar rejected by the parser");
        return None;
    }
    if parser.set_included_ranges(ranges).is_err() {
        tracing::error!("invalid included ranges for injection");
        return None;
    }
    let mut read = |byte: usize, _: ts::Point| chunk_at(rope, byte);
    let mut progress = |_: &ts::ParseState| {
        if cancel.load(Ordering::Relaxed) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let options = ts::ParseOptions::new().progress_callback(&mut progress);
    let tree = parser.parse_with_options(&mut read, old_tree, Some(options));
    if tree.is_none() {
        // A cancelled parse would otherwise be resumed by the next one.
        parser.reset();
    }
    tree
}

/// The bytes of `rope` from `byte` to the end of its chunk, empty at the end of the text.
fn chunk_at(rope: &Rope, byte: usize) -> &[u8] {
    if byte >= rope.len_bytes() {
        return &[];
    }
    let (chunk, chunk_start, _, _) = rope.chunk_at_byte(byte);
    &chunk.as_bytes()[byte - chunk_start..]
}

/// Parses the regions that `host`'s injection query selects, depth first.
/// Returns `None` when cancelled.
fn collect_layers(
    host: &Language,
    tree: &ts::Tree,
    rope: &Rope,
    depth: u8,
    cancel: &AtomicBool,
    out: &mut Vec<Layer>,
) -> Option<()> {
    if depth > MAX_INJECTION_DEPTH {
        return Some(());
    }
    let Ok(Some(query)) = host.injection_query() else {
        return Some(());
    };
    // Found first and parsed afterwards: parsing recurses and the shared
    // query cursor cannot be borrowed twice.
    for (language, ranges) in find_injections(query, tree, rope) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if out.len() >= MAX_LAYERS {
            tracing::debug!("injection limit reached, remaining regions stay unhighlighted");
            break;
        }
        let layer_tree = run_parser(&language, rope, &ranges, None, cancel)?;
        collect_layers(&language, &layer_tree, rope, depth + 1, cancel, out)?;
        out.push(Layer {
            bounds: ranges[0].start_byte..ranges[ranges.len() - 1].end_byte,
            language,
            tree: layer_tree,
            depth,
        });
    }
    Some(())
}

fn find_injections(
    query: &InjectionQuery,
    tree: &ts::Tree,
    rope: &Rope,
) -> Vec<(Arc<Language>, Vec<ts::Range>)> {
    let mut found = Vec::new();
    CURSOR.with_borrow_mut(|cursor| {
        cursor.set_byte_range(0..usize::MAX);
        let mut matches = cursor.matches(&query.query, tree.root_node(), RopeText(rope));
        while let Some(m) = matches.next() {
            let Some(content) = m.nodes_for_capture_index(query.content).next() else {
                continue;
            };
            let named = query
                .language
                .and_then(|index| m.nodes_for_capture_index(index).next())
                .and_then(|node| rope.get_byte_slice(node.byte_range()))
                .map(|text| text.to_string());
            let name = query.fixed_language[m.pattern_index]
                .as_deref()
                .map(str::to_owned)
                .or(named);
            let Some(language) = name.and_then(|n| Language::resolve_injection(language_token(&n)))
            else {
                continue;
            };
            let ranges = match &query.narrowings[m.pattern_index] {
                Some(narrowing) => narrowed_range(narrowing, content, rope)
                    .into_iter()
                    .collect(),
                None => content_ranges(content),
            };
            if !ranges.is_empty() {
                found.push((language, ranges));
            }
            if found.len() >= MAX_LAYERS {
                break;
            }
        }
    });
    found
}

/// The language word of a code fence's info string: `rust,no_run` gives `rust`.
fn language_token(info: &str) -> &str {
    info.trim()
        .trim_start_matches(['{', '.'])
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}' | ':'))
        .next()
        .unwrap_or_default()
}

/// The part of the text of `node` that `narrowing` selects, as a range of `rope`.
fn narrowed_range(narrowing: &Regex, node: ts::Node, rope: &Rope) -> Option<ts::Range> {
    let text = rope.byte_slice(node.byte_range()).to_string();
    let part = narrowed(narrowing, &text)?;
    let point = |byte: usize| {
        let row = rope.byte_to_line(byte);
        ts::Point {
            row,
            column: byte - rope.line_to_byte(row),
        }
    };
    let (start_byte, end_byte) = (node.start_byte() + part.start, node.start_byte() + part.end);
    Some(ts::Range {
        start_byte,
        end_byte,
        start_point: point(start_byte),
        end_point: point(end_byte),
    })
}

/// The node's own text: its range minus its named children, which are syntax
/// of the host (Markdown's `>` continuations) rather than content. Anonymous
/// children are the tokens the host lexed inside the text and stay.
fn content_ranges(node: ts::Node) -> Vec<ts::Range> {
    let mut ranges = Vec::new();
    let mut start_byte = node.start_byte();
    let mut start_point = node.start_position();
    let mut walk = node.walk();
    for child in node.named_children(&mut walk) {
        if child.start_byte() > start_byte {
            ranges.push(ts::Range {
                start_byte,
                end_byte: child.start_byte(),
                start_point,
                end_point: child.start_position(),
            });
        }
        start_byte = child.end_byte();
        start_point = child.end_position();
    }
    if node.end_byte() > start_byte {
        ranges.push(ts::Range {
            start_byte,
            end_byte: node.end_byte(),
            start_point,
            end_point: node.end_position(),
        });
    }
    ranges
}

/// The ranges of the text left by `changes`, applied in order, that they wrote.
fn edited_ranges(changes: &[TextChange]) -> Vec<Range<usize>> {
    let mut ranges: Vec<Range<usize>> = Vec::with_capacity(changes.len());
    for change in changes {
        for range in &mut ranges {
            let moved = |offset: usize, inside: usize| {
                if offset >= change.old_end {
                    offset - change.old_end + change.new_end
                } else if offset > change.start {
                    inside
                } else {
                    offset
                }
            };
            *range = moved(range.start, change.start)..moved(range.end, change.new_end);
        }
        ranges.push(change.start..change.new_end);
    }
    ranges
}

fn input_edit(change: &TextChange) -> ts::InputEdit {
    let point = |p: vireo_editor_core::Point| ts::Point {
        row: p.row,
        column: p.column,
    };
    ts::InputEdit {
        start_byte: change.start,
        old_end_byte: change.old_end,
        new_end_byte: change.new_end,
        start_position: point(change.start_point),
        old_end_position: point(change.old_end_point),
        new_end_position: point(change.new_end_point),
    }
}

/// Node text for query predicates, read from the rope without copying it whole.
pub(crate) struct RopeText<'a>(pub(crate) &'a Rope);

pub(crate) struct NodeChunks<'a>(Option<Chunks<'a>>);

impl<'a> Iterator for NodeChunks<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        self.0.as_mut()?.next().map(str::as_bytes)
    }
}

impl<'a> ts::TextProvider<&'a [u8]> for RopeText<'a> {
    type I = NodeChunks<'a>;

    fn text(&mut self, node: ts::Node) -> NodeChunks<'a> {
        NodeChunks(self.0.get_byte_slice(node.byte_range()).map(|s| s.chunks()))
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use vireo_editor_core::{Buffer, Edit};

    use super::*;
    use crate::LanguageRegistry;

    fn language(name: &str) -> Arc<Language> {
        LanguageRegistry::new()
            .by_name(name)
            .expect("bundled language")
    }

    fn no_cancel() -> AtomicBool {
        AtomicBool::new(false)
    }

    fn rust_item(i: usize) -> String {
        format!("fn f{i}(a: u32) -> u32 {{\n    let x = {i}; // item {i}\n    a + x\n}}\n\n")
    }

    fn rust_doc(items: usize) -> String {
        (0..items).map(rust_item).collect()
    }

    /// Deterministic pseudo-random numbers; the edits only need to vary.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, below: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from(self.0 >> 33).expect("31 bits fit") % below
        }
    }

    /// An edit that keeps the document valid Rust, so the incremental and the
    /// full parse have no error recovery to disagree about.
    fn valid_edit(buffer: &Buffer, rng: &mut Lcg) -> Vec<Edit> {
        let text = buffer.rope().to_string();
        let items: Vec<usize> = text.match_indices("fn f").map(|(at, _)| at).collect();
        let item = items[rng.next(items.len())];
        match rng.next(5) {
            0 => {
                let at = item + text[item..].find("= ").expect("let") + 2;
                let end = at + text[at..].find(';').expect("semicolon");
                vec![Edit {
                    range: at..end,
                    text: rng.next(100_000).to_string(),
                }]
            }
            1 => vec![Edit {
                range: item..item,
                text: "// inserted é\n".to_owned(),
            }],
            2 => {
                let end = item + text[item..].find("}\n").expect("end") + 2;
                vec![Edit {
                    range: item..end,
                    text: String::new(),
                }]
            }
            3 => vec![Edit {
                range: item..item,
                text: "fn extra() {\n    let s = \"a\";\n}\n".to_owned(),
            }],
            _ => {
                let at = item + text[item..].find("a + x").expect("body");
                vec![
                    Edit {
                        range: item..item,
                        text: "/* c */ ".to_owned(),
                    },
                    Edit {
                        range: at..at + 1,
                        text: "(a)".to_owned(),
                    },
                ]
            }
        }
    }

    #[test]
    fn incremental_parse_equals_full_parse() {
        let rust = language("rust");
        let mut buffer = Buffer::new(&rust_doc(40));
        let mut syntax = Syntax::parse(rust.clone(), buffer.rope(), None, &no_cancel()).unwrap();
        let mut rng = Lcg(7);

        for step in 0..60 {
            let before = buffer.version();
            let edits = valid_edit(&buffer, &mut rng);
            buffer.edit(edits).unwrap();
            let changes = buffer.changes_since(before).unwrap();

            let incremental = Syntax::parse(
                rust.clone(),
                buffer.rope(),
                Some((&syntax, &changes)),
                &no_cancel(),
            )
            .unwrap();
            let full = Syntax::parse(rust.clone(), buffer.rope(), None, &no_cancel()).unwrap();

            assert_eq!(incremental.root_sexp(), full.root_sexp(), "step {step}");
            let len = buffer.len();
            assert_eq!(
                incremental.highlights(buffer.rope(), 0..len),
                full.highlights(buffer.rope(), 0..len),
                "step {step}"
            );
            syntax = incremental;
        }
    }

    #[test]
    fn several_versions_can_be_applied_at_once() {
        let rust = language("rust");
        let mut buffer = Buffer::new(&rust_doc(30));
        let syntax = Syntax::parse(rust.clone(), buffer.rope(), None, &no_cancel()).unwrap();
        let start = buffer.version();
        let mut rng = Lcg(99);
        for _ in 0..10 {
            let edits = valid_edit(&buffer, &mut rng);
            buffer.edit(edits).unwrap();
        }
        let changes = buffer.changes_since(start).unwrap();

        let incremental = Syntax::parse(
            rust.clone(),
            buffer.rope(),
            Some((&syntax, &changes)),
            &no_cancel(),
        )
        .unwrap();
        let full = Syntax::parse(rust, buffer.rope(), None, &no_cancel()).unwrap();
        assert_eq!(incremental.root_sexp(), full.root_sexp());
    }

    #[test]
    fn previous_syntax_of_another_language_is_ignored() {
        let python = Syntax::parse(
            language("python"),
            &Rope::from_str("def f(): pass\n"),
            None,
            &no_cancel(),
        )
        .unwrap();
        let rope = Rope::from_str("fn f() {}\n");
        let reused =
            Syntax::parse(language("rust"), &rope, Some((&python, &[])), &no_cancel()).unwrap();
        let fresh = Syntax::parse(language("rust"), &rope, None, &no_cancel()).unwrap();
        assert_eq!(reused.root_sexp(), fresh.root_sexp());
    }

    #[test]
    fn markdown_reparses_after_edits() {
        let markdown = language("markdown");
        let mut buffer = Buffer::new("# T\n\nSome *em* text.\n\n```rust\nfn f() {}\n```\n");
        let syntax = Syntax::parse(markdown.clone(), buffer.rope(), None, &no_cancel()).unwrap();
        assert_eq!(syntax.layer_count(), 3);

        let before = buffer.version();
        buffer
            .edit([Edit {
                range: 12..14,
                text: "strong".to_owned(),
            }])
            .unwrap();
        let changes = buffer.changes_since(before).unwrap();
        let incremental = Syntax::parse(
            markdown.clone(),
            buffer.rope(),
            Some((&syntax, &changes)),
            &no_cancel(),
        )
        .unwrap();
        let full = Syntax::parse(markdown, buffer.rope(), None, &no_cancel()).unwrap();
        assert_eq!(incremental.root_sexp(), full.root_sexp());
        let len = buffer.len();
        assert_eq!(
            incremental.highlights(buffer.rope(), 0..len),
            full.highlights(buffer.rope(), 0..len)
        );
    }

    #[test]
    fn cancelling_before_the_start_gives_none() {
        let cancel = AtomicBool::new(true);
        let rope = Rope::from_str("fn main() {}\n");
        assert!(Syntax::parse(language("rust"), &rope, None, &cancel).is_none());
    }

    #[test]
    fn cancelling_during_the_parse_gives_none_and_leaves_the_parser_usable() {
        // Large enough that a parse cannot finish before the other thread
        // sets the flag, even in a release build.
        let big = Rope::from_str(&rust_doc(50_000));
        assert!(big.len_bytes() > 3 * 1024 * 1024 && big.len_bytes() <= MAX_PARSE_BYTES);
        let cancel = Arc::new(AtomicBool::new(false));
        let setter = {
            let cancel = Arc::clone(&cancel);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(1));
                cancel.store(true, Ordering::Relaxed);
            })
        };
        assert!(Syntax::parse(language("rust"), &big, None, &cancel).is_none());
        setter.join().unwrap();

        // The cancelled parse must not be resumed by the next one.
        let text = rust_doc(3);
        let rope = Rope::from_str(&text);
        let after = Syntax::parse(language("rust"), &rope, None, &no_cancel()).unwrap();
        let mut parser = ts::Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .unwrap();
        let fresh = parser.parse(&text, None).unwrap();
        assert_eq!(after.root_sexp(), fresh.root_node().to_sexp());
    }

    /// What an edit left out of `changed_ranges` is colored as before.
    #[test]
    fn what_the_edit_left_out_of_the_changed_ranges_is_colored_as_before() {
        let rust = language("rust");
        let mut buffer = Buffer::new(&rust_doc(300));
        let before = Syntax::parse(rust.clone(), buffer.rope(), None, &no_cancel()).unwrap();
        assert!(
            before.changed_ranges().is_none(),
            "a first parse knows no change"
        );
        let old_text = buffer.rope().clone();

        let version = buffer.version();
        // `let x = 150;` becomes `let xs = 150;`.
        let at = buffer.rope().to_string().find("let x = 150").unwrap() + 5;
        buffer
            .edit([Edit {
                range: at..at,
                text: "s".to_owned(),
            }])
            .unwrap();
        let changes = buffer.changes_since(version).unwrap();
        let after =
            Syntax::parse(rust, buffer.rope(), Some((&before, &changes)), &no_cancel()).unwrap();
        let written = after.changed_ranges().expect("an incremental parse knows");
        assert_ne!(written.len(), 0);
        assert!(
            written.iter().all(|range| range.len() < 200),
            "{written:?} is more than the item that was edited"
        );

        let old_spans = before.highlights(&old_text, 0..old_text.len_bytes());
        let new_spans = after.highlights(buffer.rope(), 0..buffer.len());
        let moved = |offset: usize| if offset >= at { offset + 1 } else { offset };
        for span in &new_spans {
            if written
                .iter()
                .any(|range| range.start < span.range.end && span.range.start < range.end)
            {
                continue;
            }
            assert!(
                old_spans.iter().any(|old| {
                    moved(old.range.start) == span.range.start
                        && moved(old.range.end) == span.range.end
                        && old.highlight == span.highlight
                }),
                "{span:?} is colored anew outside the changed ranges"
            );
        }
    }

    fn change(start: usize, old_end: usize, new_end: usize) -> TextChange {
        let at = vireo_editor_core::Point::default();
        TextChange {
            start,
            old_end,
            new_end,
            start_point: at,
            old_end_point: at,
            new_end_point: at,
        }
    }

    #[test]
    fn the_ranges_edits_wrote_follow_the_edits_after_them() {
        // Three bytes at 10, then two at the start, then the first three are cut to one.
        let ranges = edited_ranges(&[change(10, 10, 13), change(0, 0, 2)]);
        assert_eq!(ranges, [12..15, 0..2]);
        let ranges = edited_ranges(&[change(10, 10, 13), change(11, 12, 11)]);
        assert_eq!(ranges, [10..12, 11..11]);
        // An edit over the start of a range pulls it in; over all of it leaves it empty.
        assert_eq!(
            edited_ranges(&[change(10, 10, 14), change(8, 12, 8)]),
            [8..10, 8..8]
        );
        assert_eq!(edited_ranges(&[]).len(), 0);
    }

    #[test]
    fn text_over_the_limit_is_not_parsed() {
        let rope = Rope::from_str(&" ".repeat(MAX_PARSE_BYTES + 1));
        assert!(Syntax::parse(language("rust"), &rope, None, &no_cancel()).is_none());
    }

    #[test]
    fn parsing_reads_across_rope_chunks() {
        let text = rust_doc(2_000);
        let rope = Rope::from_str(&text);
        assert!(
            rope.chunks().count() > 10,
            "the test needs a multi-chunk rope"
        );
        let syntax = Syntax::parse(language("rust"), &rope, None, &no_cancel()).unwrap();

        let mut parser = ts::Parser::new();
        parser
            .set_language(&tree_sitter_rust::LANGUAGE.into())
            .unwrap();
        let expected = parser.parse(&text, None).unwrap();
        assert_eq!(syntax.root_sexp(), expected.root_node().to_sexp());
    }

    #[test]
    fn info_strings_reduce_to_the_language_word() {
        assert_eq!(language_token("rust"), "rust");
        assert_eq!(language_token("rust,no_run"), "rust");
        assert_eq!(language_token(" c++ "), "c++");
        assert_eq!(language_token("{.python}"), "python");
        assert_eq!(language_token("js title=\"a\""), "js");
        assert_eq!(language_token(""), "");
    }
}
