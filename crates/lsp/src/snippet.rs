//! Turning completion snippets into plain text plus where the cursor goes.
//!
//! Snippets (`for ${1:item} in ${2:items} {\n\t$0\n}`) are expanded to their
//! default text; the first tab stop is selected after insertion. Moving
//! between later tab stops is not supported yet, so the rest stay as text.

use std::ops::Range;

/// Expands `snippet` to plain text. The range is what to select (or where
/// to put the cursor, when empty) afterwards: the first tab stop, else the
/// final `$0`, else nothing.
pub fn expand_snippet(snippet: &str) -> (String, Option<Range<usize>>) {
    let mut out = String::with_capacity(snippet.len());
    let mut stops: Vec<(u32, Range<usize>)> = Vec::new();
    let chars: Vec<char> = snippet.chars().collect();
    let mut i = 0;
    parse(&chars, &mut i, &mut out, &mut stops, false);
    let first = stops
        .iter()
        .filter(|(number, _)| *number > 0)
        .min_by_key(|(number, range)| (*number, range.start))
        .or_else(|| stops.iter().find(|(number, _)| *number == 0))
        .map(|(_, range)| range.clone());
    (out, first)
}

/// Parses until the end, or until an unescaped `}` when `nested`.
fn parse(
    chars: &[char],
    i: &mut usize,
    out: &mut String,
    stops: &mut Vec<(u32, Range<usize>)>,
    nested: bool,
) {
    while *i < chars.len() {
        let c = chars[*i];
        match c {
            '\\' if *i + 1 < chars.len()
                && matches!(chars[*i + 1], '$' | '}' | '\\' | ',' | '|') =>
            {
                out.push(chars[*i + 1]);
                *i += 2;
            }
            '}' if nested => {
                *i += 1;
                return;
            }
            '$' => {
                *i += 1;
                dollar(chars, i, out, stops);
            }
            c => {
                out.push(c);
                *i += 1;
            }
        }
    }
}

fn number(chars: &[char], i: &mut usize) -> Option<u32> {
    let start = *i;
    while *i < chars.len() && chars[*i].is_ascii_digit() {
        *i += 1;
    }
    (*i > start)
        .then(|| chars[start..*i].iter().collect::<String>().parse().ok())
        .flatten()
}

fn name(chars: &[char], i: &mut usize) -> String {
    let start = *i;
    while *i < chars.len() && (chars[*i].is_ascii_alphanumeric() || chars[*i] == '_') {
        *i += 1;
    }
    chars[start..*i].iter().collect()
}

/// Handles what follows a `$`.
fn dollar(chars: &[char], i: &mut usize, out: &mut String, stops: &mut Vec<(u32, Range<usize>)>) {
    if let Some(n) = number(chars, i) {
        let at = out.len();
        stops.push((n, at..at));
        return;
    }
    if chars.get(*i) != Some(&'{') {
        // `$NAME`: a variable, which expands to nothing here.
        if name(chars, i).is_empty() {
            out.push('$');
        }
        return;
    }
    *i += 1;
    if let Some(n) = number(chars, i) {
        let start = out.len();
        match chars.get(*i) {
            Some(':') => {
                *i += 1;
                parse(chars, i, out, stops, true);
            }
            Some('|') => {
                // A choice: its first option is the default.
                *i += 1;
                let mut first = true;
                while *i < chars.len() {
                    let c = chars[*i];
                    *i += 1;
                    match c {
                        '|' if chars.get(*i) == Some(&'}') => {
                            *i += 1;
                            break;
                        }
                        ',' => first = false,
                        '\\' if *i < chars.len() => {
                            if first {
                                out.push(chars[*i]);
                            }
                            *i += 1;
                        }
                        c if first => out.push(c),
                        _ => {}
                    }
                }
            }
            Some('}') => *i += 1,
            _ => {}
        }
        stops.push((n, start..out.len()));
        return;
    }
    // `${NAME}` or `${NAME:default}`: the default when given.
    name(chars, i);
    match chars.get(*i) {
        Some(':') => {
            *i += 1;
            parse(chars, i, out, stops, true);
        }
        Some('}') => *i += 1,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(snippet: &str) -> (String, Option<String>) {
        let (text, range) = expand_snippet(snippet);
        let selected = range.map(|range| text[range].to_owned());
        (text, selected)
    }

    #[test]
    fn placeholders_become_their_text() {
        let (text, selected) = expand("for ${1:item} in ${2:items} {\n\t$0\n}");
        assert_eq!(text, "for item in items {\n\t\n}");
        assert_eq!(selected.as_deref(), Some("item"));
    }

    #[test]
    fn cursor_goes_to_the_first_stop_or_the_end_stop() {
        let (text, range) = expand_snippet("foo($1)$0");
        assert_eq!(text, "foo()");
        assert_eq!(range, Some(4..4));
        let (text, range) = expand_snippet("bar()$0");
        assert_eq!((text.as_str(), range), ("bar()", Some(5..5)));
        assert_eq!(expand_snippet("plain"), ("plain".to_owned(), None));
    }

    #[test]
    fn nested_choices_variables_and_escapes() {
        assert_eq!(expand("${1:a ${2:b}}").0, "a b");
        let (text, selected) = expand("${1|one,two|} x");
        assert_eq!((text.as_str(), selected.as_deref()), ("one x", Some("one")));
        assert_eq!(expand("$TM_FILENAME ${TM_LINE:7} \\$5 \\}").0, " 7 $5 }");
        assert_eq!(expand("cost: $ 5").0, "cost: $ 5");
    }

    #[test]
    fn unicode_text_keeps_byte_ranges() {
        let (text, selected) = expand("é ${1:ñandú}");
        assert_eq!(text, "é ñandú");
        assert_eq!(selected.as_deref(), Some("ñandú"));
    }
}
