//! Find and replace over the text of a buffer.

use std::borrow::Cow;
use std::ops::Range;

use regex::{Captures, Regex, RegexBuilder};
use ropey::Rope;
use thiserror::Error;

use crate::buffer::Edit;
use crate::line_ending::LineEnding;

// Highlighting a pattern like `e` in a huge file would otherwise build a
// match list as large as the file itself.
const MAX_MATCHES: usize = 100_000;

/// What to look for and how to compare it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindQuery {
    /// The text to find, or the pattern when [`FindQuery::regex`] is set.
    /// An empty query matches nothing.
    pub text: String,
    /// Distinguish upper and lower case.
    pub case_sensitive: bool,
    /// Only match whole words. A literal query that starts or ends with a
    /// non-word character is not required to touch a word boundary there.
    pub whole_word: bool,
    /// Treat `text` as a regular expression; `^` and `$` match at every line.
    pub regex: bool,
}

/// A query that cannot be compiled, such as an unbalanced regular expression.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid search pattern: {message}")]
pub struct FindError {
    /// What is wrong with the pattern, in one line.
    pub message: String,
}

impl From<regex::Error> for FindError {
    fn from(error: regex::Error) -> Self {
        // The full text repeats the pattern over several lines; the last
        // line is the part worth showing next to a search box.
        let full = error.to_string();
        let short = full
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("error: "))
            .map(str::to_owned);
        Self {
            message: short.unwrap_or(full),
        }
    }
}

#[derive(Debug, Clone)]
struct Matcher {
    regex: Regex,
    literal: bool,
}

impl FindQuery {
    fn compile(&self) -> Result<Option<Matcher>, FindError> {
        if self.text.is_empty() {
            return Ok(None);
        }
        let mut pattern = if self.regex {
            self.text.clone()
        } else {
            // The buffer only holds `\n`, so a pasted `\r\n` must match it.
            regex::escape(&LineEnding::normalize(&self.text))
        };
        if self.whole_word {
            pattern = if self.regex {
                format!(r"\b(?:{pattern})\b")
            } else {
                let leading = self.text.chars().next().is_some_and(is_word);
                let trailing = self.text.chars().next_back().is_some_and(is_word);
                format!(
                    "{}{pattern}{}",
                    if leading { r"\b" } else { "" },
                    if trailing { r"\b" } else { "" },
                )
            };
        }
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!self.case_sensitive)
            .multi_line(true)
            .build()?;
        Ok(Some(Matcher {
            regex,
            literal: !self.regex,
        }))
    }
}

/// A query paired with its replacement, compiled once so that many texts
/// can be matched without compiling the pattern again.
///
/// A regular expression replacement expands `$1` and `${name}` (`$$` is a
/// dollar sign) and reads `\n`, `\t` and `\\`.
#[derive(Debug, Clone)]
pub struct Replacer {
    matcher: Matcher,
    template: String,
}

impl FindQuery {
    /// Compiles the query with `replacement`. `None` for an empty query,
    /// which matches nothing.
    pub fn replacer(&self, replacement: &str) -> Result<Option<Replacer>, FindError> {
        Ok(self.compile()?.map(|matcher| Replacer {
            template: matcher.template(replacement).into_owned(),
            matcher,
        }))
    }
}

impl Replacer {
    /// One edit per non-empty match in `text`, in order.
    #[must_use]
    pub fn edits(&self, text: &str) -> Vec<Edit> {
        self.matcher
            .regex
            .captures_iter(text)
            .filter_map(|captures| {
                let range = captures.get(0)?.range();
                (!range.is_empty()).then(|| Edit {
                    range,
                    text: self.matcher.render(&captures, &self.template),
                })
            })
            .collect()
    }

    /// The edit that replaces the match at exactly `range` of `text`, or
    /// `None` when the query does not match there.
    #[must_use]
    pub fn edit_at(&self, text: &str, range: &Range<usize>) -> Option<Edit> {
        if range.is_empty() || range.end > text.len() || !text.is_char_boundary(range.start) {
            return None;
        }
        // Searching from the whole text keeps word boundaries and `^` aware of what precedes.
        let captures = self.matcher.regex.captures_at(text, range.start)?;
        (captures.get(0)?.range() == *range).then(|| Edit {
            range: range.clone(),
            text: self.matcher.render(&captures, &self.template),
        })
    }
}

impl Matcher {
    /// The replacement with `\n`, `\t` and `\\` resolved, since a regex
    /// replacement has no other way to produce a line break.
    fn template<'a>(&self, replacement: &'a str) -> Cow<'a, str> {
        if self.literal || !replacement.contains('\\') {
            return Cow::Borrowed(replacement);
        }
        let mut out = String::with_capacity(replacement.len());
        let mut chars = replacement.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('\\') | None => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
            }
        }
        Cow::Owned(out)
    }

    fn render(&self, captures: &Captures<'_>, template: &str) -> String {
        if self.literal {
            return template.to_owned();
        }
        let mut out = String::new();
        captures.expand(template, &mut out);
        out
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The text as one string; borrowed when the rope is a single chunk.
fn haystack(rope: &Rope) -> Cow<'_, str> {
    Cow::from(rope.slice(..))
}

/// Byte ranges of the non-empty matches in `rope`, in order and capped at
/// [`MAX_MATCHES`].
pub(crate) fn find_all(rope: &Rope, query: &FindQuery) -> Result<Vec<Range<usize>>, FindError> {
    let Some(matcher) = query.compile()? else {
        return Ok(Vec::new());
    };
    let text = haystack(rope);
    Ok(matcher
        .regex
        .find_iter(&text)
        .filter(|found| !found.is_empty())
        .map(|found| found.range())
        .take(MAX_MATCHES)
        .collect())
}

/// The edit that replaces the match at exactly `range`, or `None` when
/// `query` no longer matches there.
pub(crate) fn replace_edit(
    rope: &Rope,
    query: &FindQuery,
    range: &Range<usize>,
    replacement: &str,
) -> Result<Option<Edit>, FindError> {
    Ok(query
        .replacer(replacement)?
        .and_then(|replacer| replacer.edit_at(&haystack(rope), range)))
}

/// One edit per non-empty match, in order. Not capped, so a replacement is
/// never applied to only part of the matches.
pub(crate) fn replace_all_edits(
    rope: &Rope,
    query: &FindQuery,
    replacement: &str,
) -> Result<Vec<Edit>, FindError> {
    Ok(query
        .replacer(replacement)?
        .map(|replacer| replacer.edits(&haystack(rope)))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str) -> FindQuery {
        FindQuery {
            text: text.to_owned(),
            case_sensitive: true,
            ..FindQuery::default()
        }
    }

    fn apply(text: &str, edits: &[Edit]) -> String {
        let mut out = text.to_owned();
        for edit in edits.iter().rev() {
            out.replace_range(edit.range.clone(), &edit.text);
        }
        out
    }

    #[test]
    fn an_empty_query_has_no_replacer() {
        assert!(query("").replacer("x").expect("valid").is_none());
    }

    #[test]
    fn one_replacer_serves_many_texts() {
        let replacer = query("a").replacer("b").expect("valid").expect("some");
        assert_eq!(apply("banana", &replacer.edits("banana")), "bbnbnb");
        assert_eq!(replacer.edits("xyz"), Vec::new());
    }

    #[test]
    fn captures_expand_for_regular_expressions_only() {
        let regex = FindQuery {
            regex: true,
            ..query(r"(\w+)=(\w+)")
        };
        let replacer = regex.replacer("$2=$1").expect("valid").expect("some");
        assert_eq!(apply("a=b", &replacer.edits("a=b")), "b=a");

        let literal = query("$1").replacer("$2").expect("valid").expect("some");
        assert_eq!(apply("cost $1", &literal.edits("cost $1")), "cost $2");
    }

    #[test]
    fn an_edit_at_needs_the_exact_match() {
        let replacer = query("cat").replacer("dog").expect("valid").expect("some");
        let text = "a cat";
        let edit = replacer.edit_at(text, &(2..5)).expect("matches");
        assert_eq!((edit.range, edit.text.as_str()), (2..5, "dog"));
        assert!(replacer.edit_at(text, &(2..4)).is_none());
        assert!(replacer.edit_at(text, &(0..3)).is_none());
        assert!(replacer.edit_at(text, &(4..9)).is_none());
    }
}
