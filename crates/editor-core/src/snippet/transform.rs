//! The `/regex/format/options` that a snippet variable can carry, as in
//! `${TM_FILENAME/(.*)\..+$/$1/}`.
//!
//! The format is text with the groups of the match written in as `$1` or
//! `${1}`, and, in the braces, one of `:/upcase`, `:/downcase`,
//! `:/capitalize`, `:/pascalcase`, `:/camelcase`, `:+text` (when the group
//! matched), `:-text` or `:text` (when it did not) and `:?then:otherwise`.

use regex::{Captures, RegexBuilder};

use super::parse::RawTransform;

/// Applies `transform` to `value`. A regular expression that does not
/// compile leaves `value` as it was.
pub(super) fn apply(transform: &RawTransform, value: &str) -> String {
    let options = &transform.options;
    let Ok(regex) = RegexBuilder::new(&transform.regex)
        .case_insensitive(options.contains('i'))
        .multi_line(options.contains('m'))
        .dot_matches_new_line(options.contains('s'))
        .build()
    else {
        return value.to_owned();
    };
    let format = parse_format(&transform.format);
    // A limit of 0 replaces every match.
    let limit = usize::from(!options.contains('g'));
    regex
        .replacen(value, limit, |captures: &Captures<'_>| {
            render(&format, captures)
        })
        .into_owned()
}

/// What a group of the match turns into.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    /// The group as matched.
    Keep,
    /// The group in another case.
    Case(Case),
    /// Text, when the group matched.
    Then(String),
    /// Text, when it did not.
    Otherwise(String),
    /// One of two texts.
    Either(String, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Upper,
    Lower,
    Capitalized,
    Pascal,
    Camel,
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Text(String),
    Group(usize, Action),
}

fn render(format: &[Part], captures: &Captures<'_>) -> String {
    let mut out = String::new();
    for part in format {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Group(index, action) => {
                let matched = captures
                    .get(*index)
                    .map(|found| found.as_str())
                    .filter(|text| !text.is_empty());
                out.push_str(&render_group(action, matched));
            }
        }
    }
    out
}

/// What `action` makes of a group, `None` when it did not match.
fn render_group(action: &Action, matched: Option<&str>) -> String {
    match (action, matched) {
        (Action::Keep, found) => found.unwrap_or_default().to_owned(),
        (Action::Case(case), Some(text)) => change_case(text, *case),
        (Action::Then(then) | Action::Either(then, _), Some(_)) => then.clone(),
        (Action::Otherwise(_), Some(text)) => text.to_owned(),
        (Action::Otherwise(otherwise) | Action::Either(_, otherwise), None) => otherwise.clone(),
        (Action::Case(_) | Action::Then(_), None) => String::new(),
    }
}

fn change_case(text: &str, case: Case) -> String {
    match case {
        Case::Upper => text.to_uppercase(),
        Case::Lower => text.to_lowercase(),
        Case::Capitalized => capitalize(text),
        Case::Pascal => words(text).iter().map(|word| capitalize(word)).collect(),
        Case::Camel => {
            let mut parts = words(text).into_iter();
            let first = parts.next().map(|word| word.to_lowercase());
            first
                .into_iter()
                .chain(parts.map(|word| capitalize(&word)))
                .collect()
        }
    }
}

/// `text` with its first letter in upper case.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The words of `text`: runs of letters and digits, split again where a
/// lower case letter is followed by an upper case one.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    for c in text.chars() {
        if !c.is_alphanumeric() {
            previous = None;
            continue;
        }
        let starts = match previous {
            None => true,
            Some(before) => before.is_lowercase() && c.is_uppercase(),
        };
        match words.last_mut() {
            Some(word) if !starts => word.push(c),
            _ => words.push(c.to_string()),
        }
        previous = Some(c);
    }
    words
}

fn parse_format(format: &str) -> Vec<Part> {
    let chars: Vec<char> = format.chars().collect();
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        match c {
            '\\' => match chars.get(at) {
                Some(&escaped @ ('$' | '\\' | '}')) => {
                    text.push(escaped);
                    at += 1;
                }
                _ => text.push('\\'),
            },
            '$' => {
                if let Some((part, next)) = group(&chars, at) {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(part);
                    at = next;
                } else {
                    text.push('$');
                }
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    parts
}

/// The group written at `at`, after a `$`, and where it ends.
fn group(chars: &[char], at: usize) -> Option<(Part, usize)> {
    let digits = |from: usize| {
        let end = chars[from..]
            .iter()
            .position(|c| !c.is_ascii_digit())
            .map_or(chars.len(), |len| from + len);
        let index = chars[from..end].iter().collect::<String>().parse().ok()?;
        Some((index, end))
    };
    if chars.get(at) != Some(&'{') {
        let (index, end) = digits(at)?;
        return Some((Part::Group(index, Action::Keep), end));
    }
    let (index, end) = digits(at + 1)?;
    match chars.get(end)? {
        '}' => Some((Part::Group(index, Action::Keep), end + 1)),
        ':' => {
            let close = closing(chars, end + 1)?;
            let body: String = chars[end + 1..close].iter().collect();
            Some((Part::Group(index, action(&body)), close + 1))
        }
        _ => None,
    }
}

/// Where the `}` that closes a group is, skipping escaped ones.
fn closing(chars: &[char], from: usize) -> Option<usize> {
    let mut at = from;
    while at < chars.len() {
        match chars[at] {
            '\\' => at += 1,
            '}' => return Some(at),
            _ => {}
        }
        at += 1;
    }
    None
}

/// The action a group's body asks for, as in `/upcase` or `?then:otherwise`.
fn action(body: &str) -> Action {
    if let Some(name) = body.strip_prefix('/') {
        let case = match name {
            "upcase" => Some(Case::Upper),
            "downcase" => Some(Case::Lower),
            "capitalize" => Some(Case::Capitalized),
            "pascalcase" => Some(Case::Pascal),
            "camelcase" => Some(Case::Camel),
            _ => None,
        };
        return case.map_or(Action::Keep, Action::Case);
    }
    if let Some(then) = body.strip_prefix('+') {
        return Action::Then(unescape(then));
    }
    if let Some(otherwise) = body.strip_prefix('-') {
        return Action::Otherwise(unescape(otherwise));
    }
    if let Some(both) = body.strip_prefix('?') {
        let mut split = None;
        let mut escaped = false;
        for (at, c) in both.char_indices() {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, ':') => {
                    split = Some(at);
                    break;
                }
                _ => {}
            }
        }
        return match split {
            Some(at) => Action::Either(unescape(&both[..at]), unescape(&both[at + 1..])),
            None => Action::Then(unescape(both)),
        };
    }
    Action::Otherwise(unescape(body))
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(next) = chars.clone().next()
            && matches!(next, '$' | '\\' | '}' | ':')
        {
            out.push(next);
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(regex: &str, format: &str, options: &str, value: &str) -> String {
        apply(
            &RawTransform {
                regex: regex.to_owned(),
                format: format.to_owned(),
                options: options.to_owned(),
            },
            value,
        )
    }

    #[test]
    fn groups_are_written_in() {
        assert_eq!(run(r"(.*)\..+$", "$1", "", "main.rs"), "main");
        assert_eq!(run(r"(\w+)-(\w+)", "${2}_$1", "", "foo-bar"), "bar_foo");
        // A group that did not match, or was not asked for, is nothing.
        assert_eq!(run("(a)|(b)", "[$1$2]", "", "b"), "[b]");
        assert_eq!(run("a", "$7", "", "a"), "");
    }

    #[test]
    fn only_the_first_match_changes_unless_global() {
        assert_eq!(run("o", "0", "", "foo boo"), "f0o boo");
        assert_eq!(run("o", "0", "g", "foo boo"), "f00 b00");
        assert_eq!(run("O", "0", "gi", "foo"), "f00");
        // Nothing matching leaves the text as it was.
        assert_eq!(run("z", "0", "g", "foo"), "foo");
    }

    #[test]
    fn groups_change_case() {
        assert_eq!(run("(.*)", "${1:/upcase}", "", "snake_case"), "SNAKE_CASE");
        assert_eq!(run("(.*)", "${1:/downcase}", "", "LOUD"), "loud");
        assert_eq!(run("(.*)", "${1:/capitalize}", "", "word"), "Word");
        assert_eq!(
            run("(.*)", "${1:/pascalcase}", "", "my-file_name"),
            "MyFileName"
        );
        assert_eq!(
            run("(.*)", "${1:/camelcase}", "", "my-file_name"),
            "myFileName"
        );
        assert_eq!(run("(.*)", "${1:/camelcase}", "", "FooBar"), "fooBar");
    }

    #[test]
    fn groups_choose_text_by_whether_they_matched() {
        assert_eq!(run("(a)?b", "${1:+yes}", "", "ab"), "yes");
        assert_eq!(run("(a)?b", "${1:+yes}", "", "b"), "");
        assert_eq!(run("(a)?b", "${1:-no}", "", "b"), "no");
        assert_eq!(run("(a)?b", "${1:no}", "", "ab"), "a");
        assert_eq!(run("(a)?b", "${1:?yes:no}", "", "ab"), "yes");
        assert_eq!(run("(a)?b", "${1:?yes:no}", "", "b"), "no");
    }

    #[test]
    fn escapes_and_malformed_formats_are_text() {
        assert_eq!(run("(a)", r"\$1 $", "", "a"), "$1 $");
        assert_eq!(run("(a)", "${1", "", "a"), "${1");
        assert_eq!(run("(a)", r"${1:+a\}b}", "", "a"), "a}b");
    }

    #[test]
    fn a_broken_regular_expression_changes_nothing() {
        assert_eq!(run("(", "x", "", "text"), "text");
    }
}
