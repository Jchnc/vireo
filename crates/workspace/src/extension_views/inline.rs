//! The small markdown an extension's text can use: `**bold**`, `_italic_` and `` `code` ``.
//!
//! Nothing else is read, so a stray asterisk in a file name stays an asterisk: a marker that has
//! no closing partner is plain text, and so is a marker inside a word (`snake_case`).

use std::ops::Range;

/// How a stretch of text is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Style {
    Bold,
    Italic,
    Code,
}

/// The words with the markers taken out, and the stretches that are styled.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Spans {
    pub text: String,
    pub styled: Vec<(Range<usize>, Style)>,
}

/// Reads the markers out of `source`.
pub(super) fn parse(source: &str) -> Spans {
    let chars: Vec<char> = source.chars().collect();
    let mut spans = Spans::default();
    let mut at = 0;
    // Where the search for the closer of each style found none: there is none after it either,
    // so an opener past that point is plain text without looking again. Otherwise a text of
    // openers and no closers, which the person who writes it chooses, is read in quadratic time.
    let mut none_from: [Option<usize>; 3] = [None; 3];
    while at < chars.len() {
        if let Some((style, width)) = marker_at(&chars, at)
            && let Some(close) = closing_after(&chars, at + width, style, width, &mut none_from)
            && close > at + width
        {
            let start = spans.text.len();
            spans.text.extend(&chars[at + width..close]);
            spans.styled.push((start..spans.text.len(), style));
            at = close + width;
            continue;
        }
        spans.text.push(chars[at]);
        at += 1;
    }
    spans
}

/// The marker that opens at `at`, and how many characters it takes.
fn marker_at(chars: &[char], at: usize) -> Option<(Style, usize)> {
    match chars[at] {
        '*' if chars.get(at + 1) == Some(&'*') => Some((Style::Bold, 2)),
        '`' => Some((Style::Code, 1)),
        '_' if opens_word(chars, at) => Some((Style::Italic, 1)),
        _ => None,
    }
}

/// Whether an underscore at `at` starts a word, so one inside a name is left alone.
fn opens_word(chars: &[char], at: usize) -> bool {
    at == 0 || !chars[at - 1].is_alphanumeric()
}

/// [`closing`], remembering in `none_from` that a style has no closer from some place on.
fn closing_after(
    chars: &[char],
    from: usize,
    style: Style,
    width: usize,
    none_from: &mut [Option<usize>; 3],
) -> Option<usize> {
    let slot = &mut none_from[style as usize];
    if slot.is_some_and(|gone| from >= gone) {
        return None;
    }
    let found = closing(chars, from, style, width);
    if found.is_none() {
        *slot = Some(from);
    }
    found
}

/// Where the marker that closes a stretch opened by `style` is, from `from`.
fn closing(chars: &[char], from: usize, style: Style, width: usize) -> Option<usize> {
    (from..chars.len()).find(|&at| match style {
        Style::Bold => chars[at] == '*' && chars.get(at + 1) == Some(&'*'),
        Style::Code => chars[at] == '`',
        Style::Italic => {
            chars[at] == '_'
                && chars
                    .get(at + width)
                    .is_none_or(|next| !next.is_alphanumeric())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_are_taken_out_and_their_words_styled() {
        let spans = parse("a **bold** and _soft_ and `code`");
        assert_eq!(spans.text, "a bold and soft and code");
        assert_eq!(
            spans.styled,
            [
                (2..6, Style::Bold),
                (11..15, Style::Italic),
                (20..24, Style::Code)
            ]
        );
    }

    #[test]
    fn a_marker_without_a_partner_is_plain_text() {
        for text in ["**open", "a ` b", "_one", "5 * 3 ** 2", "****"] {
            let spans = parse(text);
            assert_eq!(spans.text, text);
            assert!(spans.styled.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_text_of_openers_without_closers_is_read_in_linear_time() {
        // Each underscore opens a word, and none can close one: it is followed by a letter.
        let text = "_a ".repeat(100_000);
        let started = std::time::Instant::now();
        let spans = parse(&text);
        assert_eq!(spans.text, text);
        assert_eq!(spans.styled.len(), 0);
        // The scan from every opener to the end took more than a minute; the bound is generous.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn underscores_inside_names_are_left_alone() {
        let spans = parse("snake_case_name and _real_");
        assert_eq!(spans.text, "snake_case_name and real");
        assert_eq!(spans.styled, [(20..24, Style::Italic)]);
    }

    #[test]
    fn styled_ranges_follow_bytes_after_wide_characters() {
        let spans = parse("é **ü**");
        assert_eq!(spans.text, "é ü");
        let (range, style) = spans.styled[0].clone();
        assert_eq!(&spans.text[range], "ü");
        assert_eq!(style, Style::Bold);
    }
}
