//! Growing a range of text to the syntax around it.

use std::ops::Range;

use ropey::Rope;
use tree_sitter as ts;

/// The smallest range of `root`'s tree that holds `range` and is larger than it.
///
/// Besides the range of each node around `range`, a node that is wrapped in a
/// pair of brackets or quotes offers what is between them, so that growing
/// goes from the words of a string to its contents, then to the string, and
/// from the arguments of a call to the list of them, then to the list with its
/// parentheses. `rope` must be the text the tree was parsed from.
pub(crate) fn grow(root: ts::Node<'_>, rope: &Rope, range: &Range<usize>) -> Option<Range<usize>> {
    let mut best: Option<Range<usize>> = None;
    let mut node = Some(root.descendant_for_byte_range(range.start, range.end)?);
    while let Some(current) = node {
        let outer = current.start_byte()..current.end_byte();
        for candidate in [Some(outer.clone()), inside_pair(rope, &outer)]
            .into_iter()
            .flatten()
        {
            let larger =
                candidate.start <= range.start && range.end <= candidate.end && candidate != *range;
            if larger
                && best
                    .as_ref()
                    .is_none_or(|best| candidate.len() < best.len())
            {
                best = Some(candidate);
            }
        }
        node = current.parent();
    }
    best
}

/// What is between the brackets or quotes `outer` starts and ends with, when
/// that is not nothing.
fn inside_pair(rope: &Rope, outer: &Range<usize>) -> Option<Range<usize>> {
    let first = rope.get_char(rope.try_byte_to_char(outer.start).ok()?)?;
    let last = rope.get_char(rope.try_byte_to_char(outer.end).ok()?.checked_sub(1)?)?;
    let closes = match first {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' | '`' => first,
        _ => return None,
    };
    let inner = outer.start + first.len_utf8()..outer.end.checked_sub(last.len_utf8())?;
    (last == closes && outer.len() > 2 * first.len_utf8() && inner.start < inner.end)
        .then_some(inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::{LanguageRegistry, Syntax};

    /// What growing from the marked range goes through, in order, as the text of each step:
    /// `|` marks a cursor and `«` `»` a selection.
    fn steps(language: &str, marked: &str) -> Vec<String> {
        let open = marked.find(['|', '«']).expect("a mark");
        let (text, range) = if marked[open..].starts_with('|') {
            (marked.replacen('|', "", 1), open..open)
        } else {
            let close = marked.find('»').expect("a closing mark");
            let text = marked.replacen('«', "", 1).replacen('»', "", 1);
            (text, open..close - '«'.len_utf8())
        };
        let rope = Rope::from_str(&text);
        let language = LanguageRegistry::new()
            .by_name(language)
            .expect("bundled language");
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parses");
        let mut found = Vec::new();
        let mut range = range;
        while let Some(next) = syntax.grow_range(&rope, range) {
            found.push(text[next.clone()].to_owned());
            range = next;
        }
        found
    }

    #[test]
    fn a_call_grows_through_its_arguments_to_the_statement_and_the_block() {
        let steps = steps("rust", "fn f() {\n    run(first, se|cond);\n}\n");
        assert_eq!(
            steps,
            [
                "second",
                "first, second",
                "(first, second)",
                "run(first, second)",
                "run(first, second);",
                "\n    run(first, second);\n",
                "{\n    run(first, second);\n}",
                "fn f() {\n    run(first, second);\n}",
                "fn f() {\n    run(first, second);\n}\n",
            ]
        );
    }

    #[test]
    fn a_string_grows_to_what_is_between_its_quotes_then_to_the_quotes() {
        let steps = steps("rust", "fn f() {\n    say(\"hello wor|ld\");\n}\n");
        assert_eq!(
            &steps[..3],
            ["hello world", "\"hello world\"", "(\"hello world\")"]
        );
    }

    #[test]
    fn a_selection_grows_to_the_smallest_range_that_holds_it() {
        let steps = steps("rust", "fn f(a: u32) -> u32 { «a + »b }\n");
        assert_eq!(steps[0], "a + b");
    }

    #[test]
    fn a_range_that_is_the_whole_document_cannot_grow() {
        let rope = Rope::from_str("fn f() {}\n");
        let language = LanguageRegistry::new().by_name("rust").expect("bundled");
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parses");
        assert_eq!(syntax.grow_range(&rope, 0..rope.len_bytes()), None);
    }

    #[test]
    fn json_values_grow_through_their_brackets() {
        let steps = steps("json", "{\"a\": [1, «2», 3]}");
        assert_eq!(steps[0], "1, 2, 3");
        assert!(steps.contains(&"1, 2, 3".to_owned()));
        assert!(steps.contains(&"[1, 2, 3]".to_owned()));
        assert_eq!(steps.last().map(String::as_str), Some("{\"a\": [1, 2, 3]}"));
    }

    #[test]
    fn code_inside_a_markdown_fence_grows_inside_its_own_syntax() {
        let steps = steps("markdown", "# T\n\n```rust\nfn f() { go(«a»); }\n```\n");
        assert_eq!(steps[0], "(a)");
        assert!(steps.contains(&"go(a)".to_owned()));
    }
}
