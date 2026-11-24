//! Moving pasted code to the indentation where it lands.

/// How a file indents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndentStyle {
    /// Display width of a tab stop.
    pub tab_width: usize,
    /// Indent with spaces rather than tabs.
    pub insert_spaces: bool,
}

impl IndentStyle {
    /// The columns the leading spaces and tabs of `line` reach.
    pub(crate) fn width_of(self, line: &str) -> usize {
        let tab = self.tab_width.max(1);
        let mut width = 0;
        for ch in line.chars() {
            match ch {
                ' ' => width += 1,
                '\t' => width += tab - width % tab,
                _ => break,
            }
        }
        width
    }

    /// An indent `width` columns wide, in tabs or spaces as the file has it. With tabs, what
    /// does not fill one is spaces.
    pub(crate) fn render(self, width: usize) -> String {
        if self.insert_spaces {
            " ".repeat(width)
        } else {
            let tab = self.tab_width.max(1);
            "\t".repeat(width / tab) + &" ".repeat(width % tab)
        }
    }
}

/// Where a block of text is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Landing {
    /// Columns of indentation at the cursor.
    pub target: usize,
    /// Whether the text goes in at the start of a line, so its first line needs an indent as well.
    pub at_line_start: bool,
    /// The indentation of the line the first line of the text was copied from, when it was
    /// copied from the middle of it, so the text of that line has none of it.
    pub first_line_indent: Option<usize>,
}

/// `text` with its indentation moved to where it lands and written in the file's style.
///
/// The block keeps its shape: its least indented line takes the indent of the target and the
/// others keep their distance from it. A first line copied from the middle of a line counts
/// with the indentation it had there. The first line is not indented, as the cursor stands where
/// it goes, unless the text lands at the start of a line. Blank lines lose their spaces, line
/// breaks become `\n` and text of one line is left alone.
pub(crate) fn reindent(text: &str, landing: Landing, style: IndentStyle) -> String {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    if lines.len() < 2 {
        return text;
    }
    let blank = |line: &str| line.trim().is_empty();
    let width = |line: &str| style.width_of(line);
    let rest = lines[1..]
        .iter()
        .filter(|line| !blank(line))
        .map(|line| width(line))
        .min();
    let first =
        (!blank(lines[0])).then(|| landing.first_line_indent.unwrap_or_else(|| width(lines[0])));
    let base = first.into_iter().chain(rest).min().unwrap_or(0);
    let mut out = String::with_capacity(text.len());
    for (index, line) in lines.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if blank(line) {
            continue;
        }
        if index > 0 || landing.at_line_start {
            out.push_str(&style.render(landing.target + width(line).saturating_sub(base)));
        }
        out.push_str(line.trim_start_matches([' ', '\t']));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACES: IndentStyle = IndentStyle {
        tab_width: 4,
        insert_spaces: true,
    };
    const TABS: IndentStyle = IndentStyle {
        tab_width: 4,
        insert_spaces: false,
    };

    /// Pastes at a cursor `target` columns in, in the middle of a line.
    fn paste(text: &str, target: usize, style: IndentStyle) -> String {
        let landing = Landing {
            target,
            at_line_start: false,
            first_line_indent: None,
        };
        reindent(text, landing, style)
    }

    /// Pastes at the start of a line, as whole lines are.
    fn paste_lines(text: &str, target: usize, style: IndentStyle) -> String {
        let landing = Landing {
            target,
            at_line_start: true,
            first_line_indent: None,
        };
        reindent(text, landing, style)
    }

    /// Pastes text whose first line came from the middle of a line indented `indent` columns.
    fn paste_from_mid_line(text: &str, indent: usize, target: usize) -> String {
        let landing = Landing {
            target,
            at_line_start: false,
            first_line_indent: Some(indent),
        };
        reindent(text, landing, SPACES)
    }

    #[test]
    fn a_block_keeps_its_shape_at_a_new_indent() {
        let block = "if ready {\n    run();\n}";
        assert_eq!(
            paste(block, 8, SPACES),
            "if ready {\n            run();\n        }"
        );
        // From deep indentation to the top.
        let deep = "        if ready {\n            run();\n        }";
        assert_eq!(paste_lines(deep, 0, SPACES), "if ready {\n    run();\n}");
    }

    #[test]
    fn pasting_at_column_zero_takes_the_common_indent_away() {
        assert_eq!(
            paste_lines("    a();\n    b();\n", 0, SPACES),
            "a();\nb();\n"
        );
        assert_eq!(paste("x\n  y\n", 0, SPACES), "x\n  y\n");
        // Already at the left, nothing moves.
        assert_eq!(paste("a\n  b\nc", 0, TABS), "a\n  b\nc");
    }

    #[test]
    fn pasting_inside_an_indented_block_moves_every_line_but_the_first() {
        let block = "first();\nsecond();\n    nested();\n";
        // The cursor is already at the indentation, so the first line stays unindented.
        assert_eq!(
            paste(block, 4, SPACES),
            "first();\n    second();\n        nested();\n"
        );
    }

    #[test]
    fn a_block_that_starts_less_indented_than_the_rest_keeps_that() {
        // Python: the body is deeper than the header, and stays so.
        assert_eq!(
            paste("def f():\n    return 1", 4, SPACES),
            "def f():\n        return 1"
        );
    }

    #[test]
    fn a_first_line_copied_from_the_middle_of_a_line_counts_with_its_old_indent() {
        // `call(` was copied from a line indented by four, after `let x = `; the rest keeps its
        // original indentation.
        let copied = "call(\n        arg,\n    )";
        assert_eq!(
            paste_from_mid_line(copied, 4, 8),
            "call(\n            arg,\n        )"
        );
        assert_eq!(paste_from_mid_line(copied, 4, 0), "call(\n    arg,\n)");
        // Without knowing where it came from, it is taken to start a line.
        assert_eq!(paste(copied, 0, SPACES), copied);
    }

    #[test]
    fn a_first_line_with_its_own_indentation_counts() {
        let copied = "    one();\n    two();\n        deeper();";
        assert_eq!(
            paste(copied, 2, SPACES),
            "one();\n  two();\n      deeper();"
        );
        // At the start of a line it is indented like the others.
        assert_eq!(
            paste_lines(copied, 2, SPACES),
            "  one();\n  two();\n      deeper();"
        );
    }

    #[test]
    fn tabs_and_spaces_become_the_style_of_the_file() {
        let mixed = "fn f() {\n\tlet a = 1;\n    let b = 2;\n\t\tlet c = 3;\n}";
        // Tabs are four columns, so the second line is as deep as the first.
        assert_eq!(
            paste(mixed, 4, SPACES),
            "fn f() {\n        let a = 1;\n        let b = 2;\n            let c = 3;\n    }"
        );
        assert_eq!(
            paste(mixed, 4, TABS),
            "fn f() {\n\t\tlet a = 1;\n\t\tlet b = 2;\n\t\t\tlet c = 3;\n\t}"
        );
        // What does not fill a tab stop stays spaces.
        assert_eq!(paste("a\nb", 6, TABS), "a\n\t  b");
    }

    #[test]
    fn tab_stops_follow_the_width_of_the_file() {
        let wide = IndentStyle {
            tab_width: 8,
            insert_spaces: true,
        };
        assert_eq!(wide.width_of("\tx"), 8);
        assert_eq!(wide.width_of("  \tx"), 8);
        assert_eq!(wide.width_of(" \t \tx"), 16);
        assert_eq!(wide.width_of("x\t"), 0);
        assert_eq!(wide.render(10), "          ");
        let tabs = IndentStyle {
            insert_spaces: false,
            ..wide
        };
        assert_eq!(tabs.render(10), "\t  ");
    }

    #[test]
    fn blank_lines_lose_their_spaces_and_do_not_set_the_indent() {
        let block = "a();\n\n        \n    b();\n  \t\n";
        assert_eq!(paste(block, 4, SPACES), "a();\n\n\n        b();\n\n");
        assert_eq!(
            paste_lines("\n    a();\n    b();", 0, SPACES),
            "\na();\nb();"
        );
    }

    #[test]
    fn windows_line_breaks_become_unix_ones() {
        let block = "a();\r\n    b();\r\n\r\n    c();\r\n";
        assert_eq!(
            paste(block, 4, SPACES),
            "a();\n        b();\n\n        c();\n"
        );
        assert_eq!(paste_lines("one\r\ntwo", 0, SPACES), "one\ntwo");
    }

    #[test]
    fn a_single_line_is_left_alone() {
        assert_eq!(paste("    let x = 1;", 8, SPACES), "    let x = 1;");
        assert_eq!(paste("", 8, SPACES), "");
        assert_eq!(paste("a\t b", 8, TABS), "a\t b");
    }

    #[test]
    fn text_after_the_indentation_is_untouched() {
        let block = "    x\n    a\t\tb  \n    c";
        assert_eq!(paste_lines(block, 0, SPACES), "x\na\t\tb  \nc");
    }
}
