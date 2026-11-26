//! The spaces around a `/` in a value, which Prettier leaves as they are written, so that
//! `font: 16px/1.5` stays that, and Biome writes with a space on each side.
//!
//! The slashes of the text and of what Biome made of it are taken in order, and where the text
//! had none of the spaces, the result loses them. When the two do not have as many, nothing is
//! changed. A slash in a function that does arithmetic stays spaced, as Prettier spaces it.

use biome_css_syntax::{CssSyntaxKind, CssSyntaxToken};
use biome_languages::css::CssFileSource;
use biome_rowan::Direction;

/// A slash of a stylesheet and whether anything stands next to it.
struct Slash {
    start: usize,
    end: usize,
    spaced_before: bool,
    spaced_after: bool,
}

/// The slashes of `text` that are not in arithmetic, or `None` when it does not parse.
fn slashes(text: &str, source: CssFileSource) -> Option<Vec<Slash>> {
    let parse = biome_css_parser::parse_css(text, source, super::css_parser_options(source));
    if parse.has_errors() {
        return None;
    }
    let mut found = Vec::new();
    for token in parse.syntax().descendants_tokens(Direction::Next) {
        if token.kind() != CssSyntaxKind::SLASH || in_arithmetic(&token) {
            continue;
        }
        let range = token.text_trimmed_range();
        found.push(Slash {
            start: usize::from(range.start()),
            end: usize::from(range.end()),
            spaced_before: token.has_leading_whitespace_or_newline()
                || token
                    .prev_token()
                    .is_some_and(|before| before.has_trailing_whitespace()),
            spaced_after: token.has_trailing_whitespace()
                || token
                    .next_token()
                    .is_some_and(|after| after.has_leading_whitespace_or_newline()),
        });
    }
    Some(found)
}

/// Whether `token` is inside a function whose arguments are an expression, where Prettier
/// writes the operators with spaces.
fn in_arithmetic(token: &CssSyntaxToken) -> bool {
    token.parent().is_some_and(|parent| {
        parent
            .ancestors()
            .filter(|node| node.kind() == CssSyntaxKind::CSS_FUNCTION)
            .filter_map(|function| function.first_token())
            .any(|name| {
                let name = name.text_trimmed().to_ascii_lowercase();
                let name = name.trim_start_matches('-');
                [
                    "calc", "min", "max", "clamp", "round", "mod", "rem", "pow", "hypot",
                ]
                .iter()
                .any(|math| name.ends_with(math))
            })
    })
}

/// `formatted`, which Biome made of `source`, with the slashes as `source` spaced them.
pub(super) fn restore(source_text: &str, formatted: &str, source: CssFileSource) -> String {
    let (Some(before), Some(after)) = (slashes(source_text, source), slashes(formatted, source))
    else {
        return formatted.to_owned();
    };
    if before.len() != after.len() {
        return formatted.to_owned();
    }
    let mut text = formatted.to_owned();
    // From the end, so that what is changed does not move what is not changed yet.
    for (written, made) in before.iter().zip(&after).rev() {
        if written.spaced_before || written.spaced_after {
            continue;
        }
        let spaces = |range: std::ops::Range<usize>| text[range].chars().all(|ch| ch == ' ');
        let mut start = made.start;
        while start > 0 && text.as_bytes()[start - 1] == b' ' {
            start -= 1;
        }
        let mut end = made.end;
        while end < text.len() && text.as_bytes()[end] == b' ' {
            end += 1;
        }
        if spaces(start..made.start) && spaces(made.end..end) {
            text.replace_range(start..end, "/");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restored(source: &str, formatted: &str) -> String {
        restore(source, formatted, CssFileSource::css())
    }

    #[test]
    fn a_slash_written_tight_stays_tight() {
        assert_eq!(
            restored(
                "a{font:16px/1.5 Arial}",
                "a {\n  font: 16px / 1.5 Arial;\n}\n"
            ),
            "a {\n  font: 16px/1.5 Arial;\n}\n"
        );
    }

    #[test]
    fn a_slash_written_with_spaces_keeps_them() {
        let css = "a {\n  grid-area: 1 / 2 / 3;\n}\n";
        assert_eq!(restored(css, css), css);
    }

    #[test]
    fn each_slash_follows_its_own_text() {
        assert_eq!(
            restored("a{b:1/2 3 / 4}", "a {\n  b: 1 / 2 3 / 4;\n}\n"),
            "a {\n  b: 1/2 3 / 4;\n}\n"
        );
    }

    #[test]
    fn arithmetic_is_left_spaced() {
        let css = "a {\n  width: calc(100% / 3);\n}\n";
        assert_eq!(restored("a{width:calc(100%/3)}", css), css);
    }

    #[test]
    fn nothing_changes_when_the_slashes_do_not_match_up() {
        let css = "a {\n  b: 1 / 2;\n}\n";
        assert_eq!(restored("a{b:1/2;c:3/4}", css), css);
        assert_eq!(restored("a{", css), css);
    }
}
