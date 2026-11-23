//! Turning completion snippets into plain text plus their tab stops.
//!
//! Snippets (`for ${1:item} in ${2:items} {\n\t$0\n}`) are expanded to their
//! default text; the editor then selects each tab stop in turn as Tab is
//! pressed.

use std::ops::Range;

/// Expands `snippet` to plain text and its tab stops, as byte ranges of
/// the text in the order Tab visits them: `$1`, `$2` and so on, then the
/// final `$0`, or the end of the text when there is none. A stop numbered
/// more than once is visited where it first appears. Empty when the
/// snippet has no stops.
pub fn expand_snippet(snippet: &str) -> (String, Vec<Range<usize>>) {
    let mut out = String::with_capacity(snippet.len());
    let mut stops: Vec<(u32, Range<usize>)> = Vec::new();
    let chars: Vec<char> = snippet.chars().collect();
    let mut i = 0;
    parse(&chars, &mut i, &mut out, &mut stops, false);
    let mut numbered: Vec<&(u32, Range<usize>)> =
        stops.iter().filter(|(number, _)| *number > 0).collect();
    // Stable, so a repeated number keeps its first place.
    numbered.sort_by_key(|(number, range)| (*number, range.start));
    numbered.dedup_by_key(|(number, _)| *number);
    let mut order: Vec<Range<usize>> = numbered
        .into_iter()
        .map(|(_, range)| range.clone())
        .collect();
    match stops.iter().find(|(number, _)| *number == 0) {
        Some((_, last)) => order.push(last.clone()),
        None if !order.is_empty() => order.push(out.len()..out.len()),
        None => {}
    }
    (out, order)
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
        let (text, stops) = expand_snippet(snippet);
        let selected = stops.first().map(|range| text[range.clone()].to_owned());
        (text, selected)
    }

    #[test]
    fn placeholders_become_their_text() {
        let (text, selected) = expand("for ${1:item} in ${2:items} {\n\t$0\n}");
        assert_eq!(text, "for item in items {\n\t\n}");
        assert_eq!(selected.as_deref(), Some("item"));
    }

    #[test]
    fn stops_come_in_tab_order_and_end_at_zero() {
        let (text, stops) = expand_snippet("for ${1:item} in ${2:items} {\n\t$0\n}");
        let visited: Vec<&str> = stops.iter().map(|range| &text[range.clone()]).collect();
        assert_eq!(visited, ["item", "items", ""]);
        assert_eq!(stops[2], 21..21);

        let (text, stops) = expand_snippet("foo($2, $1)$0");
        assert_eq!(text, "foo(, )");
        assert_eq!(stops, vec![6..6, 4..4, 7..7]);
    }

    #[test]
    fn without_a_final_stop_the_end_is_last() {
        let (text, stops) = expand_snippet("foo($1)");
        assert_eq!(text, "foo()");
        assert_eq!(stops, vec![4..4, 5..5]);
        assert_eq!(expand_snippet("bar()$0").1, vec![5..5]);
        assert_eq!(expand_snippet("plain"), ("plain".to_owned(), Vec::new()));
        // A repeated stop is visited once.
        assert_eq!(expand_snippet("$1 $1").1, vec![0..0, 1..1]);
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
