//! The tags of a document and the pairs they make: selecting what is inside a tag or the whole
//! element, going to the tag that matches, and taking a tag away and leaving what it held.

use std::collections::HashMap;
use std::ops::Range;

/// An element of a document of markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Element {
    /// The start tag, from `<` to `>`.
    pub open: Range<usize>,
    /// The end tag, when the element has one.
    pub close: Option<Range<usize>>,
}

impl Element {
    /// The whole element, from the start of its first tag to the end of its last.
    pub fn outer(&self) -> Range<usize> {
        self.open.start..self.close.as_ref().map_or(self.open.end, |close| close.end)
    }

    /// What is between its tags, when it has two.
    pub fn inner(&self) -> Option<Range<usize>> {
        self.close.as_ref().map(|close| self.open.end..close.start)
    }
}

/// A change of text: `range` is replaced by `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replacement {
    /// What is replaced.
    pub range: Range<usize>,
    /// What it is replaced with.
    pub text: String,
}

/// The elements whose text is not markup.
const RAW_TEXT: [&str; 2] = ["script", "style"];

/// The elements that have no end tag.
const VOID: [&str; 15] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr", "keygen",
];

/// The elements of `text`, in the order their start tags come in. An element that is never
/// closed has no end tag; so has one that closes itself and one that has none.
pub fn elements(text: &str) -> Vec<Element> {
    let bytes = text.as_bytes();
    let mut found: Vec<Element> = Vec::new();
    // The elements that are open: where they are in `found`, and their names.
    let mut open: Vec<(usize, String)> = Vec::new();
    // How many of them have each name, so that an end tag of a name that is not open is known to
    // close nothing without looking through them all.
    let mut counts: HashMap<String, usize> = HashMap::new();
    let mut at = 0;
    while let Some(offset) = text[at..].find('<') {
        let start = at + offset;
        let rest = &text[start..];
        if rest.starts_with("<!--") {
            at = skip_past(text, start + 4, "-->");
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            at = skip_past(text, start + 9, "]]>");
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            at = skip_past(text, start + 2, ">");
            continue;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let name = name_of(after);
            let Some(end) = text[start..].find('>').map(|end| start + end + 1) else {
                break;
            };
            let closed = name.to_ascii_lowercase();
            if counts.get(&closed).is_some_and(|open| *open > 0)
                && let Some(place) = open.iter().rposition(|(_, open)| *open == closed)
            {
                found[open[place].0].close = Some(start..end);
                for (_, gone) in open.drain(place..) {
                    if let Some(count) = counts.get_mut(&gone) {
                        *count -= 1;
                    }
                }
            }
            at = end;
            continue;
        }
        let name = name_of(&rest[1..]);
        let fragment = name.is_empty() && rest[1..].starts_with('>');
        if name.is_empty() && !fragment {
            at = start + 1;
            continue;
        }
        let Some((end, closes_itself)) = tag_end(bytes, start + 1 + name.len()) else {
            break;
        };
        let lower = name.to_ascii_lowercase();
        let index = found.len();
        found.push(Element {
            open: start..end,
            close: None,
        });
        at = end;
        if closes_itself || VOID.contains(&lower.as_str()) {
            continue;
        }
        if RAW_TEXT.contains(&lower.as_str()) {
            let from = vireo_language::web::raw_text_end(&text[end..], &lower).map(|at| end + at);
            if let Some(from) = from
                && let Some(close_end) = text[from..].find('>')
            {
                found[index].close = Some(from..from + close_end + 1);
                at = from + close_end + 1;
            } else {
                at = text.len();
            }
            continue;
        }
        *counts.entry(lower.clone()).or_default() += 1;
        open.push((index, lower));
    }
    found
}

/// Where the text goes on after `needle`, which is looked for from `from`; the end of the text
/// when it is not there.
fn skip_past(text: &str, from: usize, needle: &str) -> usize {
    text[from..]
        .find(needle)
        .map_or(text.len(), |at| from + at + needle.len())
}

/// The name that `text` starts with.
fn name_of(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
        .unwrap_or(text.len());
    &text[..end]
}

/// Where the tag whose name ends at `from` ends, and whether it closes itself; quotes and the
/// braces of JSX are read through.
fn tag_end(bytes: &[u8], from: usize) -> Option<(usize, bool)> {
    let mut at = from;
    let mut quote: Option<u8> = None;
    let mut braces = 0_usize;
    while at < bytes.len() {
        let byte = bytes[at];
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None => match byte {
                b'"' | b'\'' if braces == 0 => quote = Some(byte),
                b'{' => braces += 1,
                b'}' => braces = braces.saturating_sub(1),
                b'>' if braces == 0 => {
                    return Some((at + 1, bytes[at - 1] == b'/'));
                }
                _ => {}
            },
        }
        at += 1;
    }
    None
}

/// The range after `selection` that selects more of the document: the inside of an element or
/// the whole of it, whichever is the smallest that holds the selection and is not the same.
pub fn balance_outward(text: &str, selection: &Range<usize>) -> Option<Range<usize>> {
    ranges(text)
        .into_iter()
        .filter(|range| {
            range.start <= selection.start && selection.end <= range.end && range != selection
        })
        .min_by_key(|range| range.end - range.start)
}

/// The range inside `selection` that comes first, and the largest of those that start there,
/// that is not the same. With nothing selected it selects what is inside the element around.
pub fn balance_inward(text: &str, selection: &Range<usize>) -> Option<Range<usize>> {
    if selection.is_empty() {
        return balance_outward(text, selection);
    }
    ranges(text)
        .into_iter()
        .filter(|range| {
            selection.start <= range.start && range.end <= selection.end && range != selection
        })
        .min_by_key(|range| (range.start, std::cmp::Reverse(range.end)))
}

/// What can be selected: the inside of every element that has one, and every element.
fn ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    for element in elements(text) {
        ranges.extend(element.inner().filter(|inner| !inner.is_empty()));
        ranges.push(element.outer());
    }
    ranges
}

/// Where the cursor goes from `offset`, in a tag, to the name of the tag that goes with it.
pub fn matching_pair(text: &str, offset: usize) -> Option<usize> {
    elements(text).into_iter().rev().find_map(|element| {
        let close = element.close.as_ref()?;
        if (element.open.start..=element.open.end).contains(&offset) {
            Some(close.start + 2)
        } else if (close.start..=close.end).contains(&offset) {
            Some(element.open.start + 1)
        } else {
            None
        }
    })
}

/// The change that takes away the innermost element around `offset`, its tags and not what is
/// between them. What was on lines of its own is moved out one level, by `unit`.
pub fn remove_tag(text: &str, offset: usize, unit: &str) -> Option<Replacement> {
    let element = elements(text)
        .into_iter()
        .filter(|element| element.outer().start <= offset && offset <= element.outer().end)
        .min_by_key(|element| element.outer().len())?;
    let range = element.outer();
    let Some(inner) = element.inner() else {
        return Some(Replacement {
            range,
            text: String::new(),
        });
    };
    let content = &text[inner];
    let on_own_lines = content
        .trim_start_matches([' ', '\t'])
        .starts_with(['\n', '\r']);
    if !on_own_lines {
        return Some(Replacement {
            range,
            text: content.to_owned(),
        });
    }
    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let lines: Vec<&str> = content.lines().collect();
    let last = lines.iter().rposition(|line| !line.trim().is_empty())?;
    let first = lines.iter().position(|line| !line.trim().is_empty())?;
    let moved: Vec<&str> = lines[first..=last]
        .iter()
        .enumerate()
        .map(|(number, line)| {
            if number == 0 {
                line.trim_start()
            } else {
                line.strip_prefix(unit)
                    .unwrap_or_else(|| line.trim_start_matches([' ', '\t']))
            }
        })
        .collect();
    Some(Replacement {
        range,
        text: moved.join(newline),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outer<'a>(text: &'a str, element: &Element) -> &'a str {
        &text[element.outer()]
    }

    #[test]
    fn tags_make_pairs_and_void_ones_have_no_end() {
        let text = "<div><p>a</p><br><img src=x><span/></div>";
        let found = elements(text);
        let names: Vec<_> = found.iter().map(|element| outer(text, element)).collect();
        assert_eq!(names, [text, "<p>a</p>", "<br>", "<img src=x>", "<span/>"]);
        assert!(found[2].close.is_none());
    }

    #[test]
    fn comments_scripts_and_quotes_are_read_through() {
        let text = "<!-- <b> --><script>if (a < b) { x = '</p>' }</script><a title=\"x>y\">t</a>";
        let found = elements(text);
        assert_eq!(found.len(), 2);
        assert_eq!(
            outer(text, &found[0]),
            "<script>if (a < b) { x = '</p>' }</script>"
        );
        assert_eq!(outer(text, &found[1]), "<a title=\"x>y\">t</a>");
    }

    #[test]
    fn an_end_tag_of_raw_text_is_found_in_any_case() {
        let text = "<STYLE>a { }</Style><script>x</SCRIPT >";
        let found = elements(text);
        assert_eq!(found.len(), 2);
        assert_eq!(outer(text, &found[0]), "<STYLE>a { }</Style>");
        assert_eq!(outer(text, &found[1]), "<script>x</SCRIPT >");
    }

    #[test]
    fn a_document_of_many_tags_is_read_in_one_pass() {
        // What copies the rest of the text for each script, or looks through every open
        // element for each end tag that closes none, takes minutes on these.
        let scripts = "<script></script>".repeat(50_000);
        assert_eq!(elements(&scripts).len(), 50_000);
        let unmatched = format!("{}{}", "<a>".repeat(100_000), "</b>".repeat(100_000));
        assert_eq!(elements(&unmatched).len(), 100_000);
    }

    #[test]
    fn the_braces_of_jsx_are_read_through() {
        let text = "<A on={() => go('>')} b=\"c\">x</A>";
        let found = elements(text);
        assert_eq!(found.len(), 1);
        assert_eq!(outer(text, &found[0]), text);
    }

    #[test]
    fn an_element_that_is_never_closed_has_no_end_and_does_not_hide_the_others() {
        let text = "<ul><li>a<li>b</ul>";
        let found = elements(text);
        assert_eq!(found.len(), 3);
        assert!(found[0].close.is_some());
        assert!(found[1].close.is_none());
    }

    #[test]
    fn fragments_pair_up() {
        let text = "<><b>x</b></>";
        let found = elements(text);
        assert_eq!(outer(text, &found[0]), text);
    }

    #[test]
    fn balancing_outward_selects_the_inside_then_the_element_then_the_next() {
        let text = "<div><p>one</p><p>two</p></div>";
        let at = 9..9;
        let first = balance_outward(text, &at).unwrap();
        assert_eq!(&text[first.clone()], "one");
        let second = balance_outward(text, &first).unwrap();
        assert_eq!(&text[second.clone()], "<p>one</p>");
        let third = balance_outward(text, &second).unwrap();
        assert_eq!(&text[third.clone()], "<p>one</p><p>two</p>");
        let fourth = balance_outward(text, &third).unwrap();
        assert_eq!(&text[fourth.clone()], text);
        assert_eq!(balance_outward(text, &fourth), None);
    }

    #[test]
    fn a_cursor_in_a_tag_selects_the_element_first() {
        let text = "<div><p class=\"x\">one</p></div>";
        let first = balance_outward(text, &(8..8)).unwrap();
        assert_eq!(&text[first], "<p class=\"x\">one</p>");
    }

    #[test]
    fn balancing_inward_goes_to_the_first_thing_inside() {
        let text = "<div> <p>one</p><p>two</p></div>";
        let inside = balance_inward(text, &(0..text.len())).unwrap();
        assert_eq!(&text[inside.clone()], " <p>one</p><p>two</p>");
        let first = balance_inward(text, &inside).unwrap();
        assert_eq!(&text[first.clone()], "<p>one</p>");
        let text_of = balance_inward(text, &first).unwrap();
        assert_eq!(&text[text_of.clone()], "one");
        assert_eq!(balance_inward(text, &text_of), None);
    }

    #[test]
    fn the_cursor_goes_to_the_name_of_the_matching_tag() {
        let text = "<div><p>xyz</p></div>";
        assert_eq!(matching_pair(text, 2), Some(text.len() - 4));
        assert_eq!(matching_pair(text, text.len() - 3), Some(1));
        assert_eq!(matching_pair(text, 10), None);
        assert_eq!(matching_pair(text, 6), Some(11 + 2));
        assert_eq!(matching_pair(text, 13), Some(6));
    }

    #[test]
    fn removing_a_tag_keeps_what_it_held() {
        let text = "a <b>bold</b> b";
        let change = remove_tag(text, 7, "\t").unwrap();
        assert_eq!(change.range, 2..13);
        assert_eq!(change.text, "bold");
    }

    #[test]
    fn removing_a_tag_that_has_lines_of_its_own_moves_them_out() {
        let text = "<div>\n\t<ul>\n\t\t<li>a</li>\n\t\t<li>b</li>\n\t</ul>\n</div>";
        let at = text.find("<ul>").unwrap() + 1;
        let change = remove_tag(text, at, "\t").unwrap();
        assert_eq!(
            &text[change.range.clone()],
            "<ul>\n\t\t<li>a</li>\n\t\t<li>b</li>\n\t</ul>"
        );
        assert_eq!(change.text, "<li>a</li>\n\t<li>b</li>");
    }

    #[test]
    fn removing_a_tag_with_no_end_takes_only_it() {
        let text = "<p>a<br>b</p>";
        let change = remove_tag(text, 5, "  ").unwrap();
        assert_eq!(change.range, 4..8);
        assert_eq!(change.text, "");
    }

    #[test]
    fn removing_a_tag_outside_any_does_nothing() {
        assert_eq!(remove_tag("plain <b>x</b> text", 1, "\t"), None);
    }
}
