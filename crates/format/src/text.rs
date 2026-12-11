//! Measuring and moving text, for the formatters written here.

use unicode_width::UnicodeWidthStr;

/// The columns `text` takes in one line, where a tab takes `tab_width`.
pub fn columns(text: &str, tab_width: usize) -> usize {
    if text.is_ascii() && !text.contains('\t') {
        return text.len();
    }
    text.split('\t').map(UnicodeWidthStr::width).sum::<usize>()
        + text.matches('\t').count() * tab_width
}

/// Whether `text` ends with `suffix`, whatever the case of its ASCII letters. Only the end of
/// `text` is looked at, so that asking of a long text, again and again, takes time in proportion
/// to the asking and not to the length.
pub fn ends_with_ignore_case(text: &str, suffix: &str) -> bool {
    text.len() >= suffix.len()
        && text.as_bytes()[text.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
}

/// The whitespace that starts the line of `text` that `offset` is in.
pub fn line_indent(text: &str, offset: usize) -> &str {
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let rest = &text[start..];
    &rest[..rest.len() - rest.trim_start_matches([' ', '\t']).len()]
}

/// A comment of several lines, moved from where it was written, after `written` of indentation
/// on its first line, to `indent`: the lines after the first lose what they have of `written`
/// and gain `indent`. A comment whose lines do not all start with `written` is left as it is.
pub fn move_block(comment: &str, written: &str, indent: &str) -> String {
    let mut lines = comment.split('\n');
    let mut moved = lines.next().unwrap_or_default().to_owned();
    let rest: Vec<&str> = lines.collect();
    let fits = rest
        .iter()
        .all(|line| line.trim().is_empty() || line.starts_with(written));
    for line in rest {
        moved.push('\n');
        if !fits {
            moved.push_str(line.trim_end());
        } else if !line.trim().is_empty() {
            moved.push_str(indent);
            moved.push_str(line[written.len()..].trim_end());
        }
    }
    moved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_wide_characters_and_tabs() {
        assert_eq!(columns("abc", 4), 3);
        assert_eq!(columns("a\tb", 4), 6);
        assert_eq!(columns("日本", 4), 4);
    }

    #[test]
    fn moves_a_comment_to_its_new_indent() {
        let comment = "/*\n      * a\n      * b\n      */";
        assert_eq!(
            move_block(comment, "      ", "  "),
            "/*\n  * a\n  * b\n  */"
        );
        // Lines that do not start with the written indent stay.
        assert_eq!(move_block("/*\n x\n*/", "    ", "  "), "/*\n x\n*/");
    }

    #[test]
    fn finds_the_indent_of_a_line() {
        let text = "a\n\t  b c\n";
        assert_eq!(line_indent(text, 6), "\t  ");
        assert_eq!(line_indent(text, 0), "");
    }
}
