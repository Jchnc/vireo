//! A regular expression tried against the selection of the editor.

use regex::{Regex, RegexBuilder};

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Pattern;

/// The most matches listed.
const MOST_MATCHES: usize = 5_000;

/// The size a compiled pattern may take, so a pattern typed in a hurry cannot
/// swallow the memory.
const SIZE_LIMIT: usize = 1 << 20;

/// A pattern and the flags that went with it.
#[derive(Debug, PartialEq, Eq)]
struct Spec<'a> {
    pattern: &'a str,
    ignore_case: bool,
    multi_line: bool,
    dot_all: bool,
}

/// `/pattern/flags`, with the flags of JavaScript that the engine knows;
/// `g` is accepted and means nothing, since every match is listed.
fn slashed(text: &str) -> Option<Spec<'_>> {
    let body = text.strip_prefix('/')?;
    let end = body.rfind('/')?;
    let (pattern, flags) = (&body[..end], &body[end + 1..]);
    if pattern.is_empty() || !flags.chars().all(|flag| "gimsu".contains(flag)) {
        return None;
    }
    Some(Spec {
        pattern,
        ignore_case: flags.contains('i'),
        multi_line: flags.contains('m'),
        dot_all: flags.contains('s'),
    })
}

/// Whether the text of a pattern has anything that only a pattern has, so
/// that a path typed with slashes is not taken for one.
fn is_regex_like(pattern: &str) -> bool {
    pattern.contains(['\\', '[', '(', '*', '+', '?', '^', '$', '|', '{'])
}

fn build(spec: &Spec<'_>) -> Result<Regex, regex::Error> {
    RegexBuilder::new(spec.pattern)
        .case_insensitive(spec.ignore_case)
        .multi_line(spec.multi_line)
        .dot_matches_new_line(spec.dot_all)
        .size_limit(SIZE_LIMIT)
        .build()
}

/// The first line of an error message, which names the problem.
fn first_line(error: &regex::Error) -> String {
    let text = error.to_string();
    text.lines()
        .rev()
        .find(|line| line.contains("error:"))
        .map_or_else(
            || text.lines().next().unwrap_or_default().to_owned(),
            |line| line.trim().trim_start_matches("error: ").to_owned(),
        )
}

fn matches(regex: &Regex, text: &str) -> Vec<Answer> {
    let found: Vec<&str> = regex
        .find_iter(text)
        .take(MOST_MATCHES + 1)
        .map(|found| found.as_str())
        .collect();
    let many = found.len().min(MOST_MATCHES);
    let more = if found.len() > MOST_MATCHES { "+" } else { "" };
    let detail = match many {
        0 => "No matches in the selection".to_owned(),
        1 => "1 match in the selection".to_owned(),
        n => format!("{n}{more} matches in the selection"),
    };
    let list = found[..many].join("\n");
    let mut answers = vec![Answer::new(Glyph::Regex, detail, list.clone())];
    if many == 0 {
        "No match".clone_into(&mut answers[0].title);
        return answers;
    }
    answers[0].title = crate::one_line(&list.replace('\n', ", "));
    answers.extend(groups(regex, text));
    answers
}

/// The groups of the first match, one to a line.
fn groups(regex: &Regex, text: &str) -> Option<Answer> {
    let captures = regex.captures(text)?;
    if captures.len() < 2 {
        return None;
    }
    let names: Vec<Option<&str>> = regex.capture_names().collect();
    let lines: Vec<String> = (1..captures.len())
        .map(|at| {
            let name = names[at].map_or_else(|| at.to_string(), str::to_owned);
            let value = captures
                .get(at)
                .map_or("(no match)", |group| group.as_str());
            format!("{name}: {value}")
        })
        .collect();
    Some(Answer::new(
        Glyph::Regex,
        "Groups of the first match",
        lines.join("\n"),
    ))
}

impl PaletteTool for Pattern {
    fn name(&self) -> &'static str {
        "Regex tester"
    }

    fn about(&self) -> &'static str {
        "Try a regular expression on the selection"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Regex
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new(
            "regex",
            "<pattern> | /<pattern>/[flags]",
            "regex \\d+",
        )];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let text = request.text.trim();
        let spec = match after_keyword(text, &["regex", "regexp", "re", "grep"]) {
            Some("") => return Vec::new(),
            Some(rest) => slashed(rest).unwrap_or(Spec {
                pattern: rest,
                ignore_case: false,
                multi_line: false,
                dot_all: false,
            }),
            None => match slashed(text) {
                Some(spec) if is_regex_like(spec.pattern) => spec,
                _ => return Vec::new(),
            },
        };
        let regex = match build(&spec) {
            Ok(regex) => regex,
            Err(error) => {
                return vec![Answer::new(
                    Glyph::Regex,
                    "Not a valid pattern",
                    first_line(&error),
                )];
            }
        };
        match request.selection.filter(|selection| !selection.is_empty()) {
            Some(selection) => matches(&regex, selection),
            None => vec![Answer::new(
                Glyph::Regex,
                "Valid pattern · select some text to try it on",
                spec.pattern.to_owned(),
            )],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ask_with;

    const TEXT: &str = "mail ann@example.com or bob@test.org today";

    #[test]
    fn matches_are_listed_one_to_a_line() {
        let answers = ask_with(r"regex \w+@\w+\.\w+", Some(TEXT), false);
        assert_eq!(answers[0].text, "ann@example.com\nbob@test.org");
        assert_eq!(answers[0].detail, "2 matches in the selection");
        assert_eq!(answers[0].title, "ann@example.com, bob@test.org");
    }

    #[test]
    fn the_groups_of_the_first_match_are_given_by_number_and_name() {
        let answers = ask_with(r"regex (?<user>\w+)@(\w+)", Some(TEXT), false);
        assert_eq!(answers[1].detail, "Groups of the first match");
        assert_eq!(answers[1].text, "user: ann\n2: example");
    }

    #[test]
    fn a_pattern_with_slashes_takes_flags() {
        assert_eq!(slashed("/a+/gi").map(|spec| spec.ignore_case), Some(true));
        assert_eq!(slashed("/a/x"), None);
        assert_eq!(slashed("//"), None);
        let answers = ask_with(r"/MAIL/i", Some(TEXT), false);
        assert!(answers.is_empty(), "no regex-like part, so it is a path");
        let answers = ask_with(r"/MAIL\b/i", Some(TEXT), false);
        assert_eq!(answers[0].text, "mail");
    }

    #[test]
    fn a_path_is_not_taken_for_a_pattern() {
        assert!(ask_with("/usr/lib", Some(TEXT), false).is_empty());
        assert!(ask_with("/src/", Some(TEXT), false).is_empty());
    }

    #[test]
    fn no_match_and_no_selection_are_said() {
        assert_eq!(
            ask_with(r"regex \d{9}", Some(TEXT), false)[0].title,
            "No match"
        );
        let answers = ask_with(r"regex \d+", None, false);
        assert!(answers[0].detail.contains("select some text"));
        assert!(ask_with("regex", Some(TEXT), false).is_empty());
    }

    #[test]
    fn a_broken_pattern_says_why() {
        let answers = ask_with("regex (unclosed", Some(TEXT), false);
        assert_eq!(answers[0].detail, "Not a valid pattern");
        assert!(!answers[0].text.is_empty());
    }

    #[test]
    fn flags_change_what_matches() {
        assert_eq!(ask_with("regex /^b/m", Some("a\nb"), false)[0].text, "b");
        assert_eq!(
            ask_with("regex /a.b/s", Some("a\nb"), false)[0].text,
            "a\nb"
        );
    }
}
