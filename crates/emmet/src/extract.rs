//! Finding the abbreviation that ends at the cursor.

use crate::Syntax;

/// The abbreviation at the end of `head`, the text of the line before the cursor, if there is
/// one that is worth reading: what is written after the last character that no abbreviation has.
///
/// Brackets, braces and parentheses are kept together, so that a space or a `>` inside
/// `a[title="x y"]` or `p{a > b}` does not end the abbreviation. A `>` that ends a tag does:
/// in `<div>ul>li` the abbreviation is `ul>li`.
pub fn extract(syntax: Syntax, head: &str) -> Option<&str> {
    let start = if syntax.is_markup() {
        markup_start(head)?
    } else {
        stylesheet_start(head)?
    };
    Some(&head[start..])
}

fn markup_start(head: &str) -> Option<usize> {
    let mut start = head.len();
    // The opening characters of the brackets and braces that are being read from their end.
    let mut open: Vec<char> = Vec::new();
    let mut parentheses = 0_usize;
    for (at, c) in head.char_indices().rev() {
        if head.len() - at > crate::LONGEST_ABBREVIATION {
            return None;
        }
        if let Some(opening) = open.last() {
            if c == *opening {
                open.pop();
            }
            start = at;
            continue;
        }
        match c {
            '}' => open.push('{'),
            ']' => open.push('['),
            // A bracket or a brace that is opened and not closed is a place to type in.
            '[' | '{' => return None,
            ')' => parentheses += 1,
            '(' => {
                if parentheses == 0 {
                    break;
                }
                parentheses -= 1;
            }
            '>' if ends_tag(head, at) => break,
            c if c.is_ascii_alphanumeric() || "-_:$@#.!*+^>".contains(c) => {}
            _ => break,
        }
        start = at;
    }
    let balanced = open.is_empty() && parentheses == 0;
    (balanced && start < head.len()).then_some(start)
}

/// Whether the `>` at `at` closes a tag: what stands between it and the `<` before it is the
/// inside of one, with no `>` of its own. The nearest of the two before it is looked for, so
/// that a line of many `>` is read in a time that grows with its length and not with its square.
fn ends_tag(head: &str, at: usize) -> bool {
    let Some(from) = head[..at].rfind(['<', '>']) else {
        return false;
    };
    if head.as_bytes()[from] != b'<' {
        return false;
    }
    let inside = &head[from + 1..at];
    inside.is_empty()
        || inside.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
}

fn stylesheet_start(head: &str) -> Option<usize> {
    let mut start = head.len();
    let mut parentheses = 0_usize;
    for (at, c) in head.char_indices().rev() {
        if head.len() - at > crate::LONGEST_ABBREVIATION {
            return None;
        }
        if parentheses > 0 {
            match c {
                ')' => parentheses += 1,
                '(' => parentheses -= 1,
                _ => {}
            }
        } else {
            match c {
                ')' => parentheses += 1,
                // Inside the parentheses of a function that is not finished.
                '(' => return None,
                c if c.is_ascii_alphanumeric() || "-_:#.$@!%".contains(c) => {}
                _ => break,
            }
        }
        start = at;
    }
    (parentheses == 0 && start < head.len()).then_some(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(head: &str) -> Option<&str> {
        extract(Syntax::Html, head)
    }

    #[test]
    fn the_abbreviation_is_what_follows_the_last_space() {
        assert_eq!(html("ul>li"), Some("ul>li"));
        assert_eq!(html("    div.box>p"), Some("div.box>p"));
        assert_eq!(html("text before ul>li*3"), Some("ul>li*3"));
        assert_eq!(html("x = ul"), Some("ul"));
    }

    #[test]
    fn nothing_before_the_cursor_is_no_abbreviation() {
        assert_eq!(html(""), None);
        assert_eq!(html("    "), None);
        assert_eq!(html("a "), None);
    }

    #[test]
    fn brackets_and_braces_keep_their_spaces() {
        assert_eq!(html("x a[title=\"b c\"]"), Some("a[title=\"b c\"]"));
        assert_eq!(html("x p{a > b c}"), Some("p{a > b c}"));
        assert_eq!(html("x (a+b)*2"), Some("(a+b)*2"));
    }

    #[test]
    fn a_greater_than_that_ends_a_tag_ends_the_abbreviation() {
        assert_eq!(html("<div>ul>li"), Some("ul>li"));
        assert_eq!(html("<p class=\"x\">b"), Some("b"));
        assert_eq!(html("</div>ul"), Some("ul"));
        assert_eq!(html("<>ul"), Some("ul"));
    }

    #[test]
    fn an_arrow_is_not_the_end_of_a_tag() {
        assert_eq!(extract(Syntax::Jsx, "() => ul>li"), Some("ul>li"));
    }

    #[test]
    fn unbalanced_brackets_are_no_abbreviation() {
        assert_eq!(html("a[b"), None);
        assert_eq!(html("a{b"), None);
        assert_eq!(html("a)"), None);
    }

    #[test]
    fn characters_that_no_abbreviation_has_end_it() {
        assert_eq!(html("x=div"), Some("div"));
        assert_eq!(html("(div"), Some("div"));
        assert_eq!(html("a;b"), Some("b"));
        assert_eq!(html("\"ul"), Some("ul"));
    }

    #[test]
    fn a_declaration_is_what_follows_a_space_or_a_brace() {
        let css = |head| extract(Syntax::Css, head);
        assert_eq!(css("  m10-20"), Some("m10-20"));
        assert_eq!(css("a { bgc#fff"), Some("bgc#fff"));
        assert_eq!(css("a{pos:a"), Some("pos:a"));
        assert_eq!(css("x;dib"), Some("dib"));
        assert_eq!(css("  m10!"), Some("m10!"));
        assert_eq!(css("  "), None);
        assert_eq!(css("margin: 10px"), Some("10px"));
    }

    #[test]
    fn a_run_too_long_to_be_an_abbreviation_is_not_read() {
        let longest = crate::LONGEST_ABBREVIATION;
        assert_eq!(html(&"a>".repeat(longest)), None);
        assert_eq!(extract(Syntax::Css, &"a".repeat(longest + 1)), None);
        let fits = "a>".repeat(longest / 2);
        assert_eq!(html(&fits), Some(fits.as_str()));
    }

    #[test]
    fn a_line_of_greater_thans_is_read_in_proportion_to_its_length() {
        let line = format!("{}>", "a>".repeat(crate::LONGEST_ABBREVIATION / 2 - 1));
        assert_eq!(html(&line), Some(line.as_str()));
        // The `>` after the end of a tag is not the end of another.
        assert_eq!(html("<b>x</b>>a"), Some(">a"));
        assert_eq!(html("x<>>a"), Some(">a"));
    }

    #[test]
    fn a_function_keeps_its_parentheses() {
        let css = |head| extract(Syntax::Css, head);
        assert_eq!(css("  bgi:url(a b.png)"), Some("bgi:url(a b.png)"));
        assert_eq!(css("  trf:rotate(45deg"), None);
    }
}
