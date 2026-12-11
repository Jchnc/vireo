//! Snippets: text with places to type, as language servers send them and as
//! people write them in their snippet files.
//!
//! `for ${1:item} in ${2:items} {\n\t$0\n}` is read by [`Snippet::parse`]
//! and written out by [`Snippet::expand`] as the text to insert and, in the
//! order Tab visits them, the [`TabStop`]s in it. A stop that is written
//! more than once has the places that mirror each other; the first one is
//! where the cursor goes, and what is typed there is copied to the others.
//!
//! Variables such as `$TM_FILENAME` take their values from [`Variables`].

mod clock;
mod expand;
mod parse;
mod transform;
mod variables;

use std::ops::Range;

use parse::Node;

pub use clock::Clock;
pub use variables::{Variables, is_known as is_variable};

/// A snippet read from its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    nodes: Vec<Node>,
}

/// A place to type: where Tab stops in a snippet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabStop {
    /// Byte ranges of the expanded text that hold the stop. The first is the
    /// one the cursor goes to; the others repeat what is typed there.
    pub ranges: Vec<Range<usize>>,
    /// The options of a stop that offers a choice, the first of which is its
    /// text to begin with.
    pub choices: Vec<String>,
}

impl TabStop {
    /// A stop at one place and nothing else.
    pub fn at(range: Range<usize>) -> Self {
        Self {
            ranges: vec![range],
            choices: Vec::new(),
        }
    }

    /// Where the cursor goes.
    pub fn primary(&self) -> Range<usize> {
        self.ranges.first().cloned().unwrap_or(0..0)
    }
}

/// A snippet ready to be inserted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expansion {
    /// The text to insert.
    pub text: String,
    /// Its tab stops in the order Tab visits them: `$1`, `$2` and so on,
    /// then `$0`, or the end of the text when there is none. Empty when the
    /// snippet has no stops, which leaves the cursor after the text.
    pub stops: Vec<TabStop>,
}

impl Snippet {
    /// Reads `source`. Anything that is not one of the forms of a snippet is
    /// text, so there is no failing.
    pub fn parse(source: &str) -> Self {
        Self {
            nodes: parse::parse(source),
        }
    }

    /// The text to insert, and the places in it to type. `resolve` gives the
    /// value of a variable, or `None` when it has none.
    pub fn expand(&self, resolve: &dyn Fn(&str) -> Option<String>) -> Expansion {
        expand::expand(&self.nodes, resolve)
    }

    /// Like [`expand`](Self::expand), with the values of `variables`.
    pub fn expand_with(&self, variables: &Variables) -> Expansion {
        self.expand(&|name| variables.resolve(name))
    }
}

/// Expands `source` with no variables to give: those with a default are
/// written as it, other known ones as nothing.
pub fn expand_snippet(source: &str) -> Expansion {
    Snippet::parse(source).expand(&|_| None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the stops are, as `start..end` for each place of each, the
    /// places of a stop separated by spaces.
    fn places(expansion: &Expansion) -> Vec<String> {
        expansion
            .stops
            .iter()
            .map(|stop| {
                let places: Vec<String> = stop
                    .ranges
                    .iter()
                    .map(|range| format!("{}..{}", range.start, range.end))
                    .collect();
                places.join(" ")
            })
            .collect()
    }

    fn expand(source: &str) -> Expansion {
        expand_snippet(source)
    }

    #[test]
    fn placeholders_become_their_text_and_stops_come_in_order() {
        let expansion = expand("for ${1:item} in ${2:items} {\n\t$0\n}");
        assert_eq!(expansion.text, "for item in items {\n\t\n}");
        let visited: Vec<&str> = expansion
            .stops
            .iter()
            .map(|stop| &expansion.text[stop.primary()])
            .collect();
        assert_eq!(visited, ["item", "items", ""]);
        assert_eq!(expansion.stops[2].primary(), 21..21);

        let expansion = expand("foo($2, $1)$0");
        assert_eq!(expansion.text, "foo(, )");
        assert_eq!(places(&expansion), ["6..6", "4..4", "7..7"]);
    }

    #[test]
    fn without_a_final_stop_the_end_of_the_text_is_last() {
        let expansion = expand("foo($1)");
        assert_eq!(expansion.text, "foo()");
        assert_eq!(places(&expansion), ["4..4", "5..5"]);
        assert_eq!(places(&expand("bar()$0")), ["5..5"]);
        assert_eq!(expand("plain").stops, Vec::new());
        assert_eq!(expand("plain").text, "plain");
        assert_eq!(expand("").text, "");
    }

    #[test]
    fn a_stop_written_twice_mirrors() {
        let expansion = expand("$1 and $1, ${2:x}");
        assert_eq!(expansion.text, " and , x");
        assert_eq!(places(&expansion), ["0..0 5..5", "7..8", "8..8"]);
    }

    #[test]
    fn mirrors_take_the_text_of_the_first_placeholder_that_has_some() {
        let expansion = expand("$1-${1:name}-$1");
        assert_eq!(expansion.text, "name-name-name");
        assert_eq!(places(&expansion)[0], "0..4 5..9 10..14");
        // A mirror before the placeholder gets its text too.
        let expansion = expand("${1:a ${2:b}} ${1} ${2}");
        assert_eq!(expansion.text, "a b a b b");
        assert_eq!(places(&expansion)[0], "0..3 4..7");
        assert_eq!(places(&expansion)[1], "2..3 6..7 8..9");
    }

    #[test]
    fn choices_start_with_their_first_option() {
        let expansion = expand("${1|one,two,three|} x ${1}");
        assert_eq!(expansion.text, "one x one");
        assert_eq!(expansion.stops[0].choices, ["one", "two", "three"]);
        assert_eq!(expansion.stops[0].ranges, [0..3, 6..9]);
        assert_eq!(expansion.stops[1].choices, Vec::<String>::new());
    }

    #[test]
    fn nested_placeholders_have_stops_of_their_own() {
        let expansion = expand("${1:a ${2:b}}");
        assert_eq!(expansion.text, "a b");
        assert_eq!(places(&expansion), ["0..3", "2..3", "3..3"]);
    }

    #[test]
    fn mirrors_of_mirrors_stop_growing_at_a_limit() {
        let mut source = String::from("${1:aaaaaaaaaa}");
        for stop in 2..=14 {
            let previous = stop - 1;
            let mirrors = format!("${previous}").repeat(10);
            source = format!("{source}${{{stop}:{mirrors}}}");
        }
        let expansion = expand(&source);
        assert!(expansion.text.len() < 2 << 20);
        assert!(
            expansion
                .stops
                .iter()
                .map(|stop| stop.ranges.len())
                .sum::<usize>()
                <= 100_001
        );
    }

    #[test]
    fn a_stop_inside_itself_is_written_once() {
        let expansion = expand("${1:x$1y}");
        assert_eq!(expansion.text, "xy");
        let expansion = expand("${1:$1}");
        assert_eq!(expansion.text, "");
    }

    #[test]
    fn escapes_and_stray_signs_are_text() {
        assert_eq!(expand(r"\$1 \} \\ cost: $ 5").text, r"$1 } \ cost: $ 5");
        assert_eq!(expand("${1:abc").text, "${1:abc");
        assert_eq!(expand("${1:abc").stops, Vec::new());
    }

    #[test]
    fn unicode_text_keeps_its_byte_ranges() {
        let expansion = expand("é ${1:ñandú}");
        assert_eq!(expansion.text, "é ñandú");
        assert_eq!(&expansion.text[expansion.stops[0].primary()], "ñandú");
    }

    #[test]
    fn variables_are_replaced_by_their_values() {
        let variables = Variables {
            file: Some("/src/lib.rs".into()),
            clock: Some(Clock::at(1_709_214_309)),
            ..Variables::default()
        };
        let snippet =
            Snippet::parse("// $TM_FILENAME ${TM_FILENAME_BASE} $CURRENT_YEAR-$CURRENT_MONTH");
        assert_eq!(
            snippet.expand_with(&variables).text,
            "// lib.rs lib 2024-02"
        );
    }

    #[test]
    fn a_variable_without_a_value_is_its_default_or_nothing() {
        let none = Variables::default();
        let text = |source: &str| Snippet::parse(source).expand_with(&none).text;
        assert_eq!(text("[${TM_FILENAME:untitled}]"), "[untitled]");
        assert_eq!(text("[$TM_FILENAME]"), "[]");
        assert_eq!(text("[${CLIPBOARD:$1}]"), "[]");
        // The default may hold stops.
        let expansion = Snippet::parse("${CLIPBOARD:${1:paste}}").expand_with(&none);
        assert_eq!(expansion.text, "paste");
        assert_eq!(expansion.stops[0].primary(), 0..5);
    }

    #[test]
    fn a_variable_with_a_value_ignores_its_default() {
        let variables = Variables {
            clipboard: Some("copied".to_owned()),
            ..Variables::default()
        };
        let expansion = Snippet::parse("${CLIPBOARD:default}").expand_with(&variables);
        assert_eq!(expansion.text, "copied");
        // An empty value counts as none.
        let empty = Variables {
            clipboard: Some(String::new()),
            ..Variables::default()
        };
        assert_eq!(
            Snippet::parse("${CLIPBOARD:default}")
                .expand_with(&empty)
                .text,
            "default"
        );
    }

    #[test]
    fn an_unknown_variable_is_written_as_a_place_to_type() {
        let expansion = expand("$1 $FOO ${BAR:baz} $0");
        assert_eq!(expansion.text, " FOO baz ");
        // After the numbered stops, before the end.
        assert_eq!(places(&expansion), ["0..0", "1..4", "9..9"]);
        let expansion = expand("${NOPE}");
        assert_eq!(expansion.text, "NOPE");
        assert_eq!(places(&expansion), ["0..4", "4..4"]);
    }

    #[test]
    fn a_variable_can_be_transformed() {
        let variables = Variables {
            file: Some("/src/my-module.rs".into()),
            ..Variables::default()
        };
        let text = |source: &str| Snippet::parse(source).expand_with(&variables).text;
        assert_eq!(text(r"${TM_FILENAME/(.*)\..+$/$1/}"), "my-module");
        assert_eq!(
            text("${TM_FILENAME_BASE/(.*)/${1:/pascalcase}/}"),
            "MyModule"
        );
        assert_eq!(text("${TM_FILENAME_BASE/-/_/g}"), "my_module");
    }
}
