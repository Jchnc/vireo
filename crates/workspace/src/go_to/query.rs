//! Reading what is typed into the go-to picker.

/// A line and column to land on, both 0-based; columns count characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Jump {
    pub line: usize,
    pub column: usize,
}

/// What the box asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// Files, and whatever else matches.
    All,
    /// Commands only: `>`.
    Commands,
    /// Symbols of the file being edited only: `@`.
    Symbols,
    /// Symbols of the whole workspace only: `#`.
    Workspace,
    /// A line of the file being edited: `:42`.
    Line,
    /// The palette's tools alone: `=`.
    Tools,
    /// The list of prefixes: `?`.
    Help,
}

/// The prefixes that pick what is listed, with what each is for.
pub(crate) const PREFIXES: [(char, &str, &str); 6] = [
    ('>', "Commands", "Run a command"),
    (
        '@',
        "Symbols in file",
        "Go to a function, type or heading; @: groups them by kind",
    ),
    (
        '#',
        "Symbols in workspace",
        "Search the symbols of every file",
    ),
    (':', "Line", "Go to a line of this file, as :42 or :42:7"),
    (
        '=',
        "Tools",
        "Calculate, convert units, generate ids, passwords and text",
    ),
    ('?', "Help", "List every mode and tool, with what to type"),
];

/// What is typed, read for what it asks of the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Query<'a> {
    pub mode: Mode,
    /// What is typed after the prefix that picked the mode.
    pub text: &'a str,
}

impl<'a> Query<'a> {
    /// Reads `input`: a first character that is a prefix picks the kind of
    /// hit asked for, the rest is what to look for.
    /// A query for files only: whatever is typed names a file, even when it starts with a
    /// character that asks for something else in the picker.
    pub(crate) fn files(input: &'a str) -> Self {
        Self {
            mode: Mode::All,
            text: input.trim_start(),
        }
    }

    pub(crate) fn parse(input: &'a str) -> Self {
        let input = input.trim_start();
        let mode = match input.chars().next() {
            Some('>') => Mode::Commands,
            Some('@') => Mode::Symbols,
            // A color such as `#ff8800` is a color before it is a symbol; a
            // symbol that looks like one is searched for with a space after the `#`.
            Some('#') if is_hex_color(&input[1..]) => {
                return Self {
                    mode: Mode::All,
                    text: input,
                };
            }
            Some('#') => Mode::Workspace,
            Some(':') => Mode::Line,
            Some('=') => Mode::Tools,
            Some('?') => Mode::Help,
            _ => {
                return Self {
                    mode: Mode::All,
                    text: input,
                };
            }
        };
        // Every prefix is one byte long.
        Self {
            mode,
            text: input[1..].trim_start(),
        }
    }
}

/// Whether `digits` are the digits of a hex color: 3, 4, 6 or 8 of them.
fn is_hex_color(digits: &str) -> bool {
    matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// What follows `@` to list the symbols grouped by kind.
const GROUP_MARK: char = ':';

impl<'a> Query<'a> {
    /// For a query of symbols: what to look for, and whether to list them
    /// grouped by kind, as `@:` asks.
    pub(crate) fn symbol_search(&self) -> (&'a str, bool) {
        match self.text.strip_prefix(GROUP_MARK) {
            Some(rest) => (rest.trim(), true),
            None => (self.text.trim(), false),
        }
    }
}

impl Query<'_> {
    /// What to ask the language servers for symbols, when the box wants
    /// them: whatever follows `#`, or a longer word of a plain query.
    pub(crate) fn workspace_search(&self) -> Option<&str> {
        let text = self.text.trim();
        match self.mode {
            Mode::Workspace => (!text.is_empty()).then_some(text),
            // One letter matches too much to ask for; a line asked for
            // belongs to a file.
            Mode::All => (text.chars().count() >= MIN_WORKSPACE_SEARCH
                && split_jump(text).1.is_none())
            .then_some(text),
            _ => None,
        }
    }
}

/// The fewest characters of a plain query that search the workspace's symbols.
const MIN_WORKSPACE_SEARCH: usize = 2;

/// `12` or `12:5` (1-based, `,` works too) as a jump. Line and column zero
/// are read as the first, so that typing `0` on the way to `05` is no error.
pub(crate) fn parse_jump(text: &str) -> Option<Jump> {
    let mut parts = text.trim().splitn(2, [':', ',']);
    let line = parts.next()?.trim().parse::<usize>().ok()?;
    let column = match parts.next() {
        Some(column) => column.trim().parse::<usize>().ok()?,
        None => 1,
    };
    Some(Jump {
        line: line.saturating_sub(1),
        column: column.saturating_sub(1),
    })
}

/// A file query split from a trailing `:line` or `:line:column`, as in
/// `main.rs:42`. A colon that is not followed by digits, such as the one of
/// a drive letter, stays in the text.
pub(crate) fn split_jump(query: &str) -> (&str, Option<Jump>) {
    let query = query.trim_end();
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let Some((head, last)) = query.rsplit_once(':') else {
        return (query, None);
    };
    if last.is_empty() {
        return (head, None);
    }
    if !is_number(last) {
        return (query, None);
    }
    // `file:line:column`: the number before is the line.
    if let Some((file, line)) = head.rsplit_once(':')
        && is_number(line)
        && let Some(jump) = parse_jump(&format!("{line}:{last}"))
    {
        return (file, Some(jump));
    }
    match parse_jump(last) {
        Some(jump) => (head, Some(jump)),
        None => (query, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[expect(clippy::unnecessary_wraps, reason = "reads as the expected result")]
    fn at(line: usize, column: usize) -> Option<Jump> {
        Some(Jump { line, column })
    }

    #[test]
    fn a_prefix_picks_the_kind_of_hit() {
        assert_eq!(
            Query::parse("main"),
            Query {
                mode: Mode::All,
                text: "main"
            }
        );
        assert_eq!(
            Query::parse("  :42"),
            Query {
                mode: Mode::Line,
                text: "42"
            }
        );
        assert_eq!(Query::parse(": 7:3").text, "7:3");
        assert_eq!(Query::parse(">save").mode, Mode::Commands);
        assert_eq!(Query::parse("> save").text, "save");
        assert_eq!(Query::parse("@").mode, Mode::Symbols);
        assert_eq!(Query::parse("@ parse").text, "parse");
        assert_eq!(Query::parse("#Parser").mode, Mode::Workspace);
        // A color is not a symbol, unless a space says it is.
        assert_eq!(Query::parse("#ff8800").mode, Mode::All);
        assert_eq!(Query::parse("#fff").text, "#fff");
        assert_eq!(Query::parse("# fff").mode, Mode::Workspace);
        assert_eq!(Query::parse("#ff880").mode, Mode::Workspace);
        assert_eq!(Query::parse("?").mode, Mode::Help);
        assert_eq!(Query::parse("=2+2").mode, Mode::Tools);
        assert_eq!(Query::parse("= uuid").text, "uuid");
        assert_eq!(Query::parse("?x").text, "x");
        // Every prefix picks a mode of its own.
        for (prefix, _, _) in PREFIXES {
            assert_ne!(Query::parse(&prefix.to_string()).mode, Mode::All);
        }
        // A colon later on belongs to the file, as in `main.rs:42`.
        assert_eq!(Query::parse("main.rs:42").mode, Mode::All);
        assert_eq!(Query::parse("").mode, Mode::All);
    }

    #[test]
    fn a_colon_after_the_at_sign_groups_the_symbols() {
        fn search(input: &str) -> (&str, bool) {
            Query::parse(input).symbol_search()
        }
        assert_eq!(search("@parse"), ("parse", false));
        assert_eq!(search("@"), ("", false));
        assert_eq!(search("@:"), ("", true));
        assert_eq!(search("@: parse "), ("parse", true));
        assert_eq!(search("@ :parse"), ("parse", true));
    }

    #[test]
    fn the_workspace_is_searched_for_longer_words_and_after_a_hash() {
        let search = |input: &str| Query::parse(input).workspace_search().map(str::to_owned);
        assert_eq!(search("#Parser"), Some("Parser".to_owned()));
        assert_eq!(search("# "), None);
        assert_eq!(search("pa"), Some("pa".to_owned()));
        assert_eq!(search("p"), None);
        assert_eq!(search("main.rs:42"), None);
        assert_eq!(search(">save"), None);
        assert_eq!(search("@parse"), None);
        assert_eq!(search(""), None);
    }

    #[test]
    fn line_numbers_parse_one_based() {
        assert_eq!(parse_jump("12"), at(11, 0));
        assert_eq!(parse_jump(" 3:7 "), at(2, 6));
        assert_eq!(parse_jump("3,1"), at(2, 0));
        assert_eq!(parse_jump("0"), at(0, 0));
        assert_eq!(parse_jump("x"), None);
        assert_eq!(parse_jump(""), None);
        assert_eq!(parse_jump("4:x"), None);
    }

    #[test]
    fn a_file_query_splits_from_its_line() {
        assert_eq!(split_jump("main.rs:42"), ("main.rs", at(41, 0)));
        assert_eq!(split_jump("src/main.rs:42:7"), ("src/main.rs", at(41, 6)));
        assert_eq!(split_jump("main rs :3"), ("main rs ", at(2, 0)));
    }

    #[test]
    fn a_query_without_digits_after_the_colon_is_left_whole() {
        assert_eq!(split_jump("main.rs"), ("main.rs", None));
        assert_eq!(split_jump("main.rs:"), ("main.rs", None));
        assert_eq!(split_jump("main.rs:x"), ("main.rs:x", None));
        assert_eq!(split_jump("C:\\src\\main.rs"), ("C:\\src\\main.rs", None));
        assert_eq!(split_jump("a:b:3"), ("a:b", at(2, 0)));
    }

    #[test]
    fn a_drive_letter_is_not_a_line() {
        assert_eq!(split_jump("c:"), ("c", None));
        assert_eq!(split_jump("c:12"), ("c", at(11, 0)));
    }

    #[test]
    fn trailing_blanks_are_ignored() {
        assert_eq!(split_jump("main.rs:42  "), ("main.rs", at(41, 0)));
        assert_eq!(split_jump(""), ("", None));
        assert_eq!(split_jump(":5"), ("", at(4, 0)));
    }
}
