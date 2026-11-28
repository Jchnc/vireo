//! A list that goes over several lines, one entry to a line, as an array of paths is written in
//! a script or a configuration: `[`, the entries each followed by a comma, and the `]` on a line
//! of its own. A drop in it is told from the lines around it, which the line of the drop
//! cannot show.

use super::context::is_word;

/// What a drop in a list of several lines writes around its entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rows {
    /// What the entries are quoted with.
    pub quote: char,
    /// Written before the first entry: a comma when the entry before the drop has none, then a
    /// line break and the indentation unless the drop is on a line of its own, which has the
    /// line break already.
    pub lead: String,
    /// What starts every entry after the first, after the comma that ends the one before it.
    pub indent: String,
    /// Whether the last entry is followed by a comma too: when another entry or something
    /// else follows it, or when the list keeps a comma after its last entry.
    pub trailing: bool,
    /// How many bytes before the place the entries are written the entry before them ends, when
    /// that entry lacks the comma that the entries here need and the place is not at its end, to
    /// put the comma there: before the comment that follows it, when it has one.
    pub comma_back: Option<usize>,
    /// How many bytes after the drop the entries are written: a drop inside a comment that goes
    /// to the end of the line writes after it, where the comment ends.
    pub past: usize,
}

/// What the strings of a line leave of it for the brackets in it to be counted: what is inside
/// quotes, and a comment that goes to the end of the line, are not looked at.
fn brackets(text: &str) -> impl Iterator<Item = (usize, char)> + '_ {
    let mut open: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    let mut comment = false;
    std::iter::from_fn(move || {
        while let Some((at, c)) = chars.next() {
            if c == '\n' {
                comment = false;
                open = open.filter(|quote| *quote == '`');
                continue;
            }
            if comment {
                continue;
            }
            match (open, c) {
                (_, '\\') => {
                    chars.next();
                }
                (None, '\'' | '"' | '`') => open = Some(c),
                (Some(quote), c) if c == quote => open = None,
                (None, '/') if chars.peek().is_some_and(|next| next.1 == '/') => comment = true,
                (None, '#') if chars.peek().is_some_and(|next| next.1 == ' ') => comment = true,
                (None, '[' | ']' | '(' | ')' | '{' | '}') => return Some((at, c)),
                _ => {}
            }
        }
        None
    })
}

/// The bracket that is open at the end of `text`, which has not been closed, and where it is:
/// the one a drop there would be inside of.
fn innermost_open(text: &str) -> Option<(usize, char)> {
    let mut stack: Vec<(usize, char)> = Vec::new();
    for (at, bracket) in brackets(text) {
        match bracket {
            '[' | '(' | '{' => stack.push((at, bracket)),
            // A closer with nothing opened in what was read closes what is above it.
            _ => {
                stack.pop();
            }
        }
    }
    stack.last().copied()
}

/// Words after which a `[` starts a list instead of indexing something.
const LEADING_WORDS: &[&str] = &[
    "return", "in", "of", "yield", "await", "typeof", "case", "else", "default", "export", "do",
    "throw", "new", "and", "or", "not", "is", "if", "elif", "while", "assert",
];

/// Whether a `[` that follows `head` indexes what ends it, as `items[` does, instead of
/// opening a list, as `= [`, `([` or `vec![` do. An attribute, `#[`, is no list either.
fn indexes(head: &str) -> bool {
    let head = head.trim_end();
    if let Some(macro_head) = head.strip_suffix('!') {
        return macro_head.ends_with('#');
    }
    let Some(last) = head.chars().next_back() else {
        return false;
    };
    match last {
        '#' | ')' | ']' | '\'' | '"' | '`' => true,
        c if is_word(c) => {
            let word = head
                .rsplit(|c: char| !is_word(c))
                .next()
                .unwrap_or_default();
            !LEADING_WORDS.contains(&word)
        }
        _ => false,
    }
}

/// Whether the innermost bracket open at the end of `text` is a `[` that opens a list, not one
/// that indexes something.
pub(super) fn in_list_literal(text: &str) -> bool {
    innermost_open(text).is_some_and(|(at, bracket)| bracket == '[' && !indexes(&text[..at]))
}

/// Whether the first bracket that `text` closes without having opened it is a `]`: the list the
/// drop is in ends in what follows. Text that closes nothing is no proof either way, since only
/// a few lines of it are read.
fn list_ends_in(text: &str) -> bool {
    let mut depth = 0_u32;
    for (_, bracket) in brackets(text) {
        match bracket {
            '[' | '(' | '{' => depth += 1,
            _ if depth > 0 => depth -= 1,
            _ => return bracket == ']',
        }
    }
    true
}

/// Where a line of code ends, which is before a comment that goes to the end of it.
fn code_end(line: &str) -> usize {
    let mut open: Option<char> = None;
    let mut chars = line.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match (open, c) {
            (_, '\\') => {
                chars.next();
            }
            (None, '\'' | '"' | '`') => open = Some(c),
            (Some(quote), c) if c == quote => open = None,
            (None, '/') if chars.peek().is_some_and(|next| next.1 == '/') => return at,
            (None, '#') if chars.peek().is_some_and(|next| next.1 == ' ') => return at,
            _ => {}
        }
    }
    line.len()
}

/// What a line has before the comment that goes to the end of it, without the blanks that end it.
fn code_of(line: &str) -> &str {
    line[..code_end(line)].trim_end()
}

/// How many bytes before a drop on a line of its own, which `above` and `before` lead up to, the
/// entry on the last line of `above` ends, when it needs a comma there to be followed by
/// another: it has none, and is no opening bracket.
fn comma_back_of(above: &str, before: &str) -> Option<usize> {
    let kept = above.trim_end();
    let start = kept.rfind('\n').map_or(0, |newline| newline + 1);
    let code = code_of(&kept[start..]);
    if code.is_empty() || code.ends_with(['[', ',']) {
        return None;
    }
    Some(above.len() + before.len() - (start + code.len()))
}

fn indentation(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// The line of `lines` nearest to the end that has something in it.
fn last_filled(text: &str) -> Option<&str> {
    text.lines().rev().find(|line| !line.trim().is_empty())
}

/// What the last line of `text` that has code on it has of it: a comment is no entry.
fn last_code(text: &str) -> Option<&str> {
    text.lines()
        .rev()
        .map(code_of)
        .find(|code| !code.is_empty())
}

/// The line of `text` nearest to its start that has something in it.
fn first_filled(text: &str) -> Option<&str> {
    text.lines().find(|line| !line.trim().is_empty())
}

/// How a list indents one level deeper than the line that opens it.
fn deeper(indent: &str) -> String {
    let unit = if indent.contains('\t') { "\t" } else { "  " };
    format!("{indent}{unit}")
}

/// What dropping at the end of `before` writes when that is a place in a list of several lines,
/// from the lines `above` and `below` the line of the drop and the rest of it, `after`. `quote`
/// is what the line uses, and `trailing` whether a list that has no entry yet is written with a
/// comma after its last one, as it is in a script but not in JSON.
///
/// A drop is in such a list when the innermost bracket open at that place is a `[` and the
/// brackets that follow close it, and it lands where an entry goes: on a line with nothing else,
/// after the `[` that opens the list or after the entry that ends a line.
pub(super) fn rows_at(
    (before, after): (&str, &str),
    (above, below): (&str, &str),
    quote: char,
    trailing: bool,
) -> Option<Rows> {
    // A drop inside a comment that goes to the end of the line writes after the comment.
    let commented = code_end(before) < before.len();
    if !after.trim().is_empty() && !commented {
        return None;
    }
    let head = format!("{above}{before}");
    if !in_list_literal(&head) || !list_ends_in(below) {
        return None;
    }
    let past = if commented { after.len() } else { 0 };
    let ending = before.trim_end();
    let code = code_of(before);
    let (lead, indent, lacks_comma, comma_back) = if ending.is_empty() {
        // On a line of its own: the entries line up with the one before, or sit a level under
        // the line that opens the list.
        let previous = last_filled(above)?;
        let indent = if code_of(previous).ends_with('[') {
            first_filled(below)
                .map(indentation)
                .filter(|below| below.len() > indentation(previous).len())
                .map_or_else(|| deeper(indentation(previous)), str::to_owned)
        } else {
            indentation(previous).to_owned()
        };
        let lead = if before.is_empty() {
            indent.clone()
        } else {
            String::new()
        };
        let indent = if before.is_empty() {
            indent
        } else {
            before.to_owned()
        };
        (lead, indent, false, comma_back_of(above, before))
    } else {
        // At the end of the line that opens the list, or of an entry: the entries start the
        // lines that follow.
        let line = indentation(before);
        let indent = if code.ends_with('[') {
            first_filled(below)
                .map(indentation)
                .filter(|below| below.len() > line.len())
                .map_or_else(|| deeper(line), str::to_owned)
        } else {
            line.to_owned()
        };
        let lacks_comma = !code.is_empty() && !code.ends_with(['[', ',']);
        let comma_back = if code.is_empty() {
            // A line of a comment only: the entry above it is the one that lacks the comma.
            comma_back_of(above, before)
        } else if lacks_comma && commented {
            // The comma goes after the entry, before its comment, not into the comment.
            Some(before.len() - code.len())
        } else {
            None
        };
        (format!("\n{indent}"), indent, lacks_comma, comma_back)
    };
    // Something follows the entries unless the list closes right away; a list that closes keeps
    // the way the entries before the drop were written.
    let closes = first_filled(below).is_none_or(|next| next.trim_start().starts_with(']'));
    let kept = match entry_before(above, code) {
        Some(line) if line.ends_with(',') => true,
        Some(line) if line.ends_with('[') => trailing,
        Some(_) => false,
        None => trailing,
    };
    // The comma of an entry that has a comment after it is written before the comment.
    let lead = if lacks_comma && !commented {
        format!(",{lead}")
    } else {
        lead
    };
    Some(Rows {
        quote,
        lead,
        indent,
        trailing: !closes || (kept && !lacks_comma),
        comma_back: comma_back.map(|back| back + past),
        past,
    })
}

/// What the entries before the drop end with: the code before it on its line when that has
/// something in it, else the last line of code above.
fn entry_before<'a>(above: &'a str, code: &'a str) -> Option<&'a str> {
    if code.is_empty() {
        last_code(above)
    } else {
        Some(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows for a drop at the `|` of `text`.
    fn at(text: &str) -> Option<Rows> {
        let at = text.find('|').expect("a | marks the drop");
        let (head, tail) = (&text[..at], &text[at + 1..]);
        let line = head.rfind('\n').map_or(0, |newline| newline + 1);
        let (above, before) = head.split_at(line);
        let (after, below) = tail.split_once('\n').unwrap_or((tail, ""));
        rows_at((before, after), (above, below), '\'', true)
    }

    fn written(rows: &Rows, entries: &[&str]) -> String {
        let quoted: Vec<String> = entries
            .iter()
            .map(|entry| format!("{0}{entry}{0}", rows.quote))
            .collect();
        let separator = format!(",\n{}", rows.indent);
        let comma = if rows.trailing { "," } else { "" };
        format!("{}{}{comma}", rows.lead, quoted.join(&separator))
    }

    #[test]
    fn a_blank_line_between_entries_takes_entries_lined_up_with_the_ones_before() {
        let rows = at("const f = [\n  'a.ts',\n|\n  'b.ts',\n];").expect("a list");
        assert_eq!(rows.indent, "  ");
        assert_eq!(written(&rows, &["x", "y"]), "  'x',\n  'y',");
    }

    #[test]
    fn the_caret_in_the_indentation_of_a_blank_line_keeps_it() {
        let rows = at("const f = [\n  'a.ts',\n    |\n];").expect("a list");
        assert_eq!(written(&rows, &["x", "y"]), "'x',\n    'y',");
    }

    #[test]
    fn a_list_that_has_no_entries_yet_goes_a_level_under_its_opening_line() {
        let rows = at("  const f = [\n|\n  ];").expect("a list");
        assert_eq!(written(&rows, &["x"]), "    'x',");
        let tabbed = at("\tconst f = [\n|\n\t];").expect("a list");
        assert_eq!(written(&tabbed, &["x"]), "\t\t'x',");
    }

    #[test]
    fn the_end_of_the_line_that_opens_the_list_starts_a_line_for_each_entry() {
        let rows = at("const f = [|\n  'a.ts',\n];").expect("a list");
        assert_eq!(written(&rows, &["x", "y"]), "\n  'x',\n  'y',");
        let rows = at("const f = [|\n];").expect("a list");
        assert_eq!(written(&rows, &["x"]), "\n  'x',");
    }

    #[test]
    fn the_end_of_an_entry_that_has_its_comma_continues_the_list() {
        let rows = at("const f = [\n  'a.ts',|\n  'b.ts',\n];").expect("a list");
        assert_eq!(written(&rows, &["x", "y"]), "\n  'x',\n  'y',");
    }

    #[test]
    fn the_end_of_an_entry_that_has_none_gets_the_comma_it_needs() {
        let rows = at("const f = [\n  'a.ts'|\n];").expect("a list");
        assert_eq!(rows.lead, ",\n  ");
        // The last entry of a list that keeps no comma after it, as JSON has none.
        let rows = at("[\n  \"a.json\"|\n]").expect("a list");
        assert_eq!(written(&rows, &["x", "y"]), ",\n  'x',\n  'y'");
    }

    #[test]
    fn an_entry_without_its_comma_is_told_to_get_one_when_the_drop_is_on_a_line_after_it() {
        let back = |text: &str| at(text).expect("a list").comma_back;
        assert_eq!(
            back(
                "const f = [
  'a.ts'
|
];"
            ),
            Some(1)
        );
        // Wherever the drop is on the lines after it, and whatever the entry is followed by.
        assert_eq!(
            back(
                "const f = [
  'a.ts'

  |
];"
            ),
            Some(4)
        );
        assert_eq!(
            back(
                "const f = [
  'a.ts' // note
|
];"
            ),
            Some(9)
        );
        assert_eq!(
            back(
                "const f = [
  'a.ts'
|
  'b.ts',
];"
            ),
            Some(1)
        );
        // Not an entry that has its comma, the opening of the list, or a comment alone.
        assert_eq!(
            back(
                "const f = [
  'a.ts',
|
];"
            ),
            None
        );
        assert_eq!(
            back(
                "const f = [
|
];"
            ),
            None
        );
        assert_eq!(
            back(
                "const f = [
  'a.ts', // note
|
];"
            ),
            None
        );
        assert_eq!(
            back(
                "const f = [
  // 'a.ts'
|
];"
            ),
            None
        );
        // A comment sign inside a string is no comment.
        assert_eq!(
            back(
                "const f = [
  'a//b.ts'
|
];"
            ),
            Some(1)
        );
        // At the end of an entry, the comma goes with what is written.
        assert_eq!(
            back(
                "const f = [
  'a.ts'|
];"
            ),
            None
        );
    }

    #[test]
    fn a_list_that_keeps_no_comma_after_the_last_entry_is_not_given_one() {
        let rows = at("[\n  \"a.json\",\n  \"b.json\"\n|\n]").expect("a list");
        assert!(!rows.trailing);
        let rows = at("[\n  \"a.json\",\n|\n]").expect("a list");
        assert!(rows.trailing);
        let first = rows_at(("  ", ""), ("[\n", "\n]"), '"', false).expect("a list");
        assert!(!first.trailing);
    }

    #[test]
    fn what_follows_the_drop_needs_a_comma_after_the_last_entry() {
        let rows = at("[\n  \"a.json\"\n|\n  \"b.json\"\n]").expect("a list");
        assert!(rows.trailing);
    }

    #[test]
    fn only_a_list_that_ends_where_the_brackets_close_it_is_one() {
        // Between braces, or parentheses, or outside of any.
        assert_eq!(at("const o = {\n|\n};"), None);
        assert_eq!(at("run(\n|\n);"), None);
        assert_eq!(at("const a = 1;\n|\n"), None);
        // A list already closed.
        assert_eq!(at("const f = ['a'];\n|\n"), None);
        // An index that something other than a bracket closes.
        assert_eq!(at("const f = [\n|\n)"), None);
        // Something else on the line of the drop.
        assert_eq!(at("const f = [\n  |'a.ts',\n];"), None);
    }

    #[test]
    fn an_index_that_goes_over_lines_is_no_list() {
        assert_eq!(
            at("const a = foo[
|
];"),
            None
        );
        assert_eq!(
            at("const a = foo[
  i|
];"),
            None
        );
        assert_eq!(
            at("let a = grid[x][
|
];"),
            None
        );
        assert_eq!(
            at("let a = f(x)[
|
];"),
            None
        );
        assert_eq!(
            at("let a = \"abc\"[
|
];"),
            None
        );
        assert_eq!(
            at("#[
|
]"),
            None
        );
        assert_eq!(
            at("#![
|
]"),
            None
        );
    }

    #[test]
    fn what_opens_a_list_is_told_from_what_indexes() {
        for head in [
            "const f = [",
            "foo([",
            "return [",
            "let f = vec![",
            "{ files: [",
            "x, [",
            "items = (
  [",
            "yield [",
            "[",
        ] {
            let text = format!(
                "{head}
|
]"
            );
            assert!(at(&text).is_some(), "{head} opens a list");
        }
    }

    #[test]
    fn strings_and_comments_do_not_count_as_brackets() {
        let rows = at("const f = [\n  ']',\n  // [ ]\n|\n];");
        assert!(rows.is_some());
        assert!(at("const f = '[';\n|\n").is_none());
    }
}
