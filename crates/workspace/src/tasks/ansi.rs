//! Removing terminal escape sequences from text.

use std::borrow::Cow;

/// `text` without the escape sequences that color, move the cursor or set
/// the title: CSI (`ESC [`), OSC (`ESC ]`, ended by BEL or `ESC \`) and the
/// short forms such as `ESC ( B`. Text without any is returned as it is.
pub(crate) fn strip(text: &str) -> Cow<'_, str> {
    if !text.contains('\u{1b}') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // Parameters and intermediates, then a final byte.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            // A string, ended by BEL or the string terminator.
            Some(']' | 'P' | '_' | '^' | 'X') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            // Intermediates (`ESC ( B`), then a final byte.
            Some(c) if ('\u{20}'..='\u{2f}').contains(&c) => {
                for c in chars.by_ref() {
                    if !('\u{20}'..='\u{2f}').contains(&c) {
                        break;
                    }
                }
            }
            // A sequence of two characters, such as `ESC =`.
            Some(_) | None => {}
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_not_copied() {
        assert!(matches!(strip("error: x"), Cow::Borrowed("error: x")));
    }

    #[test]
    fn colors_and_attributes_go() {
        assert_eq!(
            strip("\u{1b}[1m\u{1b}[91merror\u{1b}[0m: \u{1b}[38;5;208mbad\u{1b}[0m"),
            "error: bad"
        );
        assert_eq!(strip("\u{1b}[38;2;1;2;3mx\u{1b}[39;49m"), "x");
    }

    #[test]
    fn cursor_and_erase_sequences_go() {
        assert_eq!(strip("a\u{1b}[2K\u{1b}[1Gb\u{1b}[?25lc"), "abc");
    }

    #[test]
    fn titles_and_links_go_whatever_ends_them() {
        assert_eq!(strip("\u{1b}]0;cargo build\u{7}text"), "text");
        assert_eq!(strip("\u{1b}]0;title\u{1b}\\text"), "text");
        assert_eq!(
            strip("\u{1b}]8;;file:///a.rs\u{1b}\\a.rs\u{1b}]8;;\u{1b}\\"),
            "a.rs"
        );
    }

    #[test]
    fn short_sequences_go() {
        assert_eq!(strip("\u{1b}(Bplain\u{1b}="), "plain");
    }

    #[test]
    fn a_sequence_cut_off_by_the_end_of_the_text_goes_too() {
        assert_eq!(strip("text\u{1b}[3"), "text");
        assert_eq!(strip("text\u{1b}"), "text");
    }

    #[test]
    fn other_characters_survive() {
        assert_eq!(strip("\u{1b}[31m✖ héllo → 世界\u{1b}[0m"), "✖ héllo → 世界");
    }
}
