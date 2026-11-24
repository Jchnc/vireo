//! What every match of a query must contain, so that files without it can be
//! skipped.
//!
//! The query's pattern is parsed and reduced to a conjunction of clauses; a
//! clause holds for a file when the file contains at least one of the clause's
//! literal strings. Strings shorter than a trigram say nothing, so a clause
//! with one is dropped, and a pattern without any usable clause (`\d+`, `ab`)
//! requires nothing: every file is a candidate. The reduction only ever
//! weakens a pattern, so a file that has a match always satisfies it.

use std::mem;

use regex_syntax::hir::{Class, Hir, HirKind};

use crate::text::SearchQuery;
use crate::trigram::{self, Trigram};

/// Most strings a set of exact alternatives may grow to.
const MAX_EXACT: usize = 16;
/// Longest string, in bytes, an exact alternative may grow to.
const MAX_EXACT_LEN: usize = 128;
/// Most characters a class is spelled out for.
const MAX_CLASS: usize = 8;
/// Most strings a clause built from alternatives may hold.
const MAX_ALTERNATIVES: usize = 64;

/// Folded strings, one of which has to appear.
type Alternatives = Vec<Vec<u8>>;

/// What a file must contain to have a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Requirement {
    /// Every clause must hold.
    clauses: Vec<Clause>,
}

/// One of the strings of a clause must appear, which takes all the trigrams
/// of that string to appear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Clause {
    pub(crate) alternatives: Vec<Vec<Trigram>>,
}

impl Requirement {
    /// The requirement of `query`, or `None` when it asks for nothing an
    /// index could answer.
    pub(crate) fn of(query: &SearchQuery) -> Option<Self> {
        let pattern = if query.regex {
            query.text.clone()
        } else {
            regex_syntax::escape(&query.text)
        };
        let hir = regex_syntax::ParserBuilder::new()
            .case_insensitive(!query.case_sensitive)
            .build()
            .parse(&pattern)
            .ok()?;
        let clauses: Vec<Clause> = analyse(&hir)
            .into_clauses()
            .into_iter()
            .map(|alternatives| Clause {
                alternatives: alternatives.iter().map(|text| distinct(text)).collect(),
            })
            .collect();
        (!clauses.is_empty()).then_some(Self { clauses })
    }

    pub(crate) fn clauses(&self) -> &[Clause] {
        &self.clauses
    }
}

fn distinct(text: &[u8]) -> Vec<Trigram> {
    let mut trigrams: Vec<Trigram> = trigram::trigrams_of(text).collect();
    trigrams.sort_unstable();
    trigrams.dedup();
    trigrams
}

/// What is known about the text an expression matches.
struct Info {
    /// Every string the expression can match, when there are few.
    exact: Option<Alternatives>,
    /// What a match must contain, for what `exact` does not cover.
    clauses: Vec<Alternatives>,
}

impl Info {
    fn any() -> Self {
        Self {
            exact: None,
            clauses: Vec::new(),
        }
    }

    fn exactly(strings: Alternatives) -> Self {
        Self {
            exact: Some(strings),
            clauses: Vec::new(),
        }
    }

    /// The exact strings, if any, become one more clause.
    fn into_clauses(mut self) -> Vec<Alternatives> {
        if let Some(exact) = self.exact.take() {
            push_clause(&mut self.clauses, exact);
        }
        self.clauses
    }
}

fn analyse(hir: &Hir) -> Info {
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => Info::exactly(vec![Vec::new()]),
        HirKind::Literal(literal) => match std::str::from_utf8(&literal.0) {
            Ok(_) => Info::exactly(vec![trigram::folded(&literal.0)]),
            Err(_) => Info::any(),
        },
        HirKind::Class(class) => spelled_out(class).map_or_else(Info::any, Info::exactly),
        HirKind::Capture(capture) => analyse(&capture.sub),
        HirKind::Repetition(repetition) if repetition.min >= 1 => {
            let info = analyse(&repetition.sub);
            if repetition.max == Some(1) {
                info
            } else {
                Info {
                    exact: None,
                    clauses: info.into_clauses(),
                }
            }
        }
        HirKind::Repetition(_) => Info::any(),
        HirKind::Concat(parts) => concatenation(parts),
        HirKind::Alternation(branches) => alternation(branches),
    }
}

/// The strings of a class that is small enough to list.
fn spelled_out(class: &Class) -> Option<Alternatives> {
    let mut strings = Alternatives::new();
    match class {
        Class::Unicode(class) => {
            for range in class.iter() {
                for character in range.start()..=range.end() {
                    if strings.len() >= MAX_CLASS {
                        return None;
                    }
                    let mut buffer = [0; 4];
                    strings.push(trigram::folded(
                        character.encode_utf8(&mut buffer).as_bytes(),
                    ));
                }
            }
        }
        Class::Bytes(class) => {
            for range in class.iter() {
                for byte in range.start()..=range.end() {
                    // Past ASCII a byte is half of a character, which folding
                    // reads whole.
                    if strings.len() >= MAX_CLASS || !byte.is_ascii() {
                        return None;
                    }
                    strings.push(trigram::folded(&[byte]));
                }
            }
        }
    }
    strings.sort_unstable();
    strings.dedup();
    Some(strings)
}

/// Every string of `left` followed by every string of `right`, if that stays
/// small.
fn product(left: &Alternatives, right: &Alternatives) -> Option<Alternatives> {
    if left.len().saturating_mul(right.len()) > MAX_EXACT {
        return None;
    }
    let mut joined = Alternatives::new();
    for head in left {
        for tail in right {
            if head.len() + tail.len() > MAX_EXACT_LEN {
                return None;
            }
            joined.push([head.as_slice(), tail.as_slice()].concat());
        }
    }
    joined.sort_unstable();
    joined.dedup();
    Some(joined)
}

/// Adds `alternatives` to `clauses` unless one of them is too short, or has a
/// line break, for the clause to narrow anything down.
fn push_clause(clauses: &mut Vec<Alternatives>, alternatives: Alternatives) {
    let usable = !alternatives.is_empty()
        && alternatives
            .iter()
            .all(|text| text.len() >= 3 && !text.contains(&b'\n'));
    if usable {
        clauses.push(alternatives);
    }
}

fn concatenation(parts: &[Hir]) -> Info {
    let mut clauses = Vec::new();
    // The text that has to come next in a match, while it is known.
    let mut run: Alternatives = vec![Vec::new()];
    let mut exact = true;
    for part in parts {
        let info = analyse(part);
        if let Some(next) = info.exact {
            if let Some(joined) = product(&run, &next) {
                run = joined;
            } else {
                exact = false;
                push_clause(&mut clauses, mem::replace(&mut run, next));
            }
        } else {
            exact = false;
            push_clause(&mut clauses, mem::replace(&mut run, vec![Vec::new()]));
            clauses.extend(info.clauses);
        }
    }
    if exact {
        return Info::exactly(run);
    }
    push_clause(&mut clauses, run);
    Info {
        exact: None,
        clauses,
    }
}

fn alternation(branches: &[Hir]) -> Info {
    let infos: Vec<Info> = branches.iter().map(analyse).collect();
    if infos.iter().all(|info| info.exact.is_some()) {
        let mut union: Alternatives = infos
            .iter()
            .filter_map(|info| info.exact.clone())
            .flatten()
            .collect();
        union.sort_unstable();
        union.dedup();
        if union.len() <= MAX_EXACT {
            return Info::exactly(union);
        }
    }
    // Any one branch may be the one that matches, so the file has to satisfy
    // the weakest requirement of all of them: one clause of each, joined.
    let mut joined = Alternatives::new();
    for info in infos {
        let Some(best) = info.into_clauses().into_iter().max_by_key(shortest) else {
            return Info::any();
        };
        joined.extend(best);
    }
    joined.sort_unstable();
    joined.dedup();
    if joined.len() > MAX_ALTERNATIVES {
        return Info::any();
    }
    Info {
        exact: None,
        clauses: vec![joined],
    }
}

/// The length of the shortest string of a clause: the longer, the fewer files
/// it lets through.
fn shortest(alternatives: &Alternatives) -> usize {
    alternatives.iter().map(Vec::len).min().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn requirement(text: &str, regex: bool, case_sensitive: bool) -> Option<Requirement> {
        Requirement::of(&SearchQuery {
            text: text.to_owned(),
            case_sensitive,
            whole_word: false,
            regex,
        })
    }

    /// The strings of each clause, as text.
    fn trigram_counts(text: &str, regex: bool) -> Vec<Vec<String>> {
        let Some(requirement) = requirement(text, regex, false) else {
            return Vec::new();
        };
        requirement
            .clauses()
            .iter()
            .map(|clause| {
                let mut found: Vec<String> = clause
                    .alternatives
                    .iter()
                    .map(|trigrams| format!("{}", trigrams.len()))
                    .collect();
                found.sort();
                found
            })
            .collect()
    }

    #[test]
    fn a_literal_needs_its_trigrams() {
        let required = requirement("needle", false, true).expect("a requirement");
        let [clause] = required.clauses() else {
            panic!("one clause");
        };
        // nee, eed, edl, dle
        assert_eq!(
            clause.alternatives,
            [{
                let mut expected: Vec<Trigram> = trigram::trigrams_of(b"needle").collect();
                expected.sort_unstable();
                expected
            }]
        );
    }

    #[test]
    fn short_queries_and_open_patterns_need_nothing() {
        assert_eq!(requirement("ab", false, true), None);
        assert_eq!(requirement(r"\d+", true, true), None);
        assert_eq!(requirement(".*", true, true), None);
        assert_eq!(requirement("a|bcd", true, true), None);
        // The pattern is not valid; the matcher reports that.
        assert_eq!(requirement("(unclosed", true, true), None);
    }

    #[test]
    fn case_makes_no_difference_to_what_is_required() {
        let folded = requirement("NeedLe", false, true);
        assert_eq!(folded, requirement("needle", false, false));
        assert_eq!(folded, requirement("NEEDLE", false, false));
    }

    #[test]
    fn literals_either_side_of_an_open_part_are_both_required() {
        // "foo" and "bar" each make a clause; `.*` and `\d` need nothing.
        assert_eq!(trigram_counts(r"foo.*bar", true), [["1"], ["1"]]);
        assert_eq!(trigram_counts(r"foo\d+bar", true).len(), 2);
        // A literal that is too short is not worth a clause.
        assert_eq!(trigram_counts(r"fo.*bar", true).len(), 1);
    }

    #[test]
    fn alternatives_are_any_of() {
        assert_eq!(trigram_counts("foo|bar", true), [["1", "1"]]);
        // One branch asking for nothing frees the whole alternation.
        assert_eq!(trigram_counts("foo|\\d+", true), Vec::<Vec<String>>::new());
        // Nested ones that stay small are spelled out as alternatives.
        assert_eq!(trigram_counts("(foo|bar)baz", true), [["4", "4"]]);
    }

    #[test]
    fn optional_and_repeated_parts_are_weighed_by_their_minimum() {
        assert_eq!(trigram_counts("(foo)?", true), Vec::<Vec<String>>::new());
        assert_eq!(trigram_counts("(foo)*", true), Vec::<Vec<String>>::new());
        assert_eq!(trigram_counts("(foo)+", true), [["1"]]);
        assert_eq!(trigram_counts("(foo){2}", true), [["1"]]);
    }

    #[test]
    fn anchors_and_word_boundaries_do_not_break_a_literal() {
        assert_eq!(
            requirement(r"\bfoo\b", true, true),
            requirement("foo", false, true)
        );
        assert_eq!(
            requirement("^foo$", true, true),
            requirement("foo", false, true)
        );
    }

    #[test]
    fn small_classes_are_spelled_out() {
        assert_eq!(trigram_counts("gr[ae]y", true), [["2", "2"]]);
        // A class of many characters is a gap.
        assert_eq!(trigram_counts("abc[a-z]def", true).len(), 2);
    }

    #[test]
    fn unicode_case_folds_stay_inside_the_requirement() {
        // `k` also matches the Kelvin sign when case is ignored; both fold to
        // `k`, so the requirement is the same one.
        assert_eq!(
            requirement("kelvin", false, false),
            requirement("\u{212A}elvin", false, false)
        );
        // Non-ASCII letters with a case keep one alternative per spelling.
        let required = requirement("\u{e9}t\u{e9}", false, false).expect("a requirement");
        assert_eq!(required.clauses()[0].alternatives.len(), 4);
    }
}
