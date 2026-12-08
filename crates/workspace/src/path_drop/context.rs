//! Where in a file a path is dropped, and what that asks of how it is
//! written: bare between the quotes of a string, quoted after an `import`,
//! as a link in Markdown, or as plain text.

use std::path::Path;

use super::rows::{Rows, in_list_literal, rows_at};

/// The kind of file being edited, which decides how a path is written in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Family {
    /// JavaScript and TypeScript, whose imports leave the extension out.
    Script,
    /// Style sheets, with `@import` and `url(`.
    Style,
    /// HTML and its kin, where a path sits in an attribute.
    Markup,
    Markdown,
    /// Any other code or configuration, with strings.
    Code,
    /// Prose, and what has no file or kind to tell: quotes mean nothing.
    Plain,
}

impl Family {
    /// The family of the file at `path`, or of the language named
    /// `language` when the document has no file.
    pub(super) fn of(path: Option<&Path>, language: Option<&str>) -> Self {
        let extension = path
            .and_then(Path::extension)
            .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
        match extension.as_deref() {
            Some(
                "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte",
            ) => Self::Script,
            Some("css" | "scss" | "sass" | "less" | "pcss" | "styl") => Self::Style,
            Some("html" | "htm" | "xhtml" | "xml" | "svg") => Self::Markup,
            Some("md" | "markdown" | "mdx") => Self::Markdown,
            Some("txt" | "text" | "log") => Self::Plain,
            Some(_) => Self::Code,
            None => match language.map(str::to_ascii_lowercase).as_deref() {
                Some("markdown") => Self::Markdown,
                Some("javascript" | "typescript" | "tsx" | "jsx") => Self::Script,
                Some("css" | "scss" | "sass" | "less") => Self::Style,
                Some("html" | "xml") => Self::Markup,
                _ => Self::Plain,
            },
        }
    }
}

/// How the text around the drop wants a path to be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Context {
    /// Inside a string: the path goes in as it is, and several paths close
    /// and open the string between them. `import` when the line imports
    /// something, which is when a script leaves the extension out.
    Quoted { quote: char, import: bool },
    /// Inside `url(` or the parentheses of a Markdown link: as it is.
    Bare,
    /// After `import`, `from` or `@import`, outside quotes: the path brings
    /// its own quotes.
    Import { quote: char },
    /// Between the brackets of a list on one line, outside quotes: each path brings its own
    /// quotes and a comma follows it.
    List { quote: char },
    /// In a list that goes over several lines, on a line of its own or at the end of the one
    /// that opens it or of an entry: each path brings its own quotes and a comma, and takes a
    /// line.
    Rows(Rows),
    /// In the text of a Markdown file: a link, or an image for a picture.
    Link,
    /// Anywhere else: a path from the root of the workspace.
    Plain,
}

/// The lines around a drop: the text of its line `before` it and `after` it, and the lines
/// `above` that line and `below` it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Around<'a> {
    pub before: &'a str,
    pub after: &'a str,
    pub above: &'a str,
    pub below: &'a str,
}

impl Context {
    /// The context of a drop in a file of `family`, where a list may keep a comma after its
    /// last entry when `trailing`.
    pub(super) fn at(family: Family, around: Around<'_>, trailing: bool) -> Self {
        match family {
            Family::Plain => Self::Plain,
            Family::Markdown => {
                if in_link_destination(around.before) {
                    Self::Bare
                } else {
                    Self::Link
                }
            }
            _ => Self::in_code(family, around, trailing),
        }
    }

    fn in_code(family: Family, around: Around<'_>, trailing: bool) -> Self {
        let Around {
            before,
            after,
            above,
            below,
        } = around;
        let import = family == Family::Script && imports(before);
        if let Some(quote) =
            open_quote(before).filter(|quote| *quote != '\'' || after.contains(*quote))
        {
            return Self::Quoted { quote, import };
        }
        if family == Family::Style && in_url(before) {
            return Self::Bare;
        }
        if matches!(family, Family::Script | Family::Code) && in_list(before, after) {
            let default = if family == Family::Script { '\'' } else { '"' };
            return Self::List {
                quote: line_quote(before, after).unwrap_or(default),
            };
        }
        if matches!(family, Family::Script | Family::Code) {
            let default = if family == Family::Script { '\'' } else { '"' };
            let quote = line_quote(before, after)
                .or_else(|| {
                    let entry = above.lines().rev().find(|line| !line.trim().is_empty())?;
                    line_quote(entry, "")
                })
                .unwrap_or(default);
            if let Some(rows) = rows_at((before, after), (above, below), quote, trailing) {
                return Self::Rows(rows);
            }
        }
        let head = before.trim_end();
        let wants_path = match family {
            Family::Script => {
                ends_with_word(head, "from")
                    || ends_with_word(head, "import")
                    || head.ends_with("require(")
                    || head.ends_with("import(")
            }
            Family::Style => ["@import", "@use", "@forward"]
                .iter()
                .any(|at| head.ends_with(at)),
            _ => false,
        };
        if wants_path {
            let default = if family == Family::Script { '\'' } else { '"' };
            let quote = line_quote(before, after).unwrap_or(default);
            return Self::Import { quote };
        }
        Self::Plain
    }
}

/// The first quote the line uses, which a path written in it follows.
fn line_quote(before: &str, after: &str) -> Option<char> {
    before
        .chars()
        .chain(after.chars())
        .find(|c| matches!(c, '\'' | '"'))
}

/// Whether the drop is between the brackets of a list that the line opens and closes: a `[` that
/// opens a list before it that nothing has closed, and a `]`, or a comma, right after it.
fn in_list(before: &str, after: &str) -> bool {
    in_list_literal(before) && after.trim_start().starts_with([']', ','])
}

/// The quote of the string a line is in at its end, if any. A `//` outside
/// a string starts a comment, which has no strings.
fn open_quote(before: &str) -> Option<char> {
    let mut open = None;
    let mut chars = before.chars().peekable();
    while let Some(c) = chars.next() {
        match (open, c) {
            (_, '\\') => {
                chars.next();
            }
            (None, '\'' | '"' | '`') => open = Some(c),
            (Some(quote), c) if c == quote => open = None,
            (None, '/') if chars.peek() == Some(&'/') => return None,
            _ => {}
        }
    }
    open
}

/// Whether the line imports something: it has `import`, `from`, `export`
/// or `require(` before the drop.
fn imports(before: &str) -> bool {
    ["import", "from", "export"]
        .iter()
        .any(|word| contains_word(before, word))
        || before.contains("require(")
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        let end = at + word.len();
        !text[..at].ends_with(is_word) && !text[end..].starts_with(is_word)
    })
}

fn ends_with_word(text: &str, word: &str) -> bool {
    text.strip_suffix(word)
        .is_some_and(|rest| !rest.ends_with(is_word))
}

pub(super) fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Whether `before` ends inside the parentheses of a CSS `url(`.
fn in_url(before: &str) -> bool {
    before
        .rfind("url(")
        .is_some_and(|at| !before[at..].contains(')'))
}

/// Whether `before` ends inside the destination of a Markdown link: after
/// `](`, with no space unless the destination is in angle brackets.
fn in_link_destination(before: &str) -> bool {
    let Some(at) = before.rfind("](") else {
        return false;
    };
    let rest = &before[at + 2..];
    !rest.contains(')') && (rest.starts_with('<') || !rest.contains(char::is_whitespace))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(family: Family, line: &str) -> Context {
        let (before, after) = line.split_once('|').expect("a | marks the drop");
        let around = Around {
            before,
            after,
            ..Around::default()
        };
        Context::at(family, around, true)
    }

    /// The context of a drop at the `|` of a text of several lines.
    fn at_lines(family: Family, text: &str) -> Context {
        let at = text.find('|').expect("a | marks the drop");
        let (head, tail) = (&text[..at], &text[at + 1..]);
        let start = head.rfind('\n').map_or(0, |newline| newline + 1);
        let (above, before) = head.split_at(start);
        let (after, below) = tail.split_once('\n').unwrap_or((tail, ""));
        let around = Around {
            before,
            after,
            above,
            below,
        };
        Context::at(family, around, true)
    }

    #[test]
    fn the_family_comes_from_the_extension_then_the_language() {
        let of = |path: &str| Family::of(Some(Path::new(path)), None);
        assert_eq!(of("a/App.TSX"), Family::Script);
        assert_eq!(of("a.scss"), Family::Style);
        assert_eq!(of("index.html"), Family::Markup);
        assert_eq!(of("README.md"), Family::Markdown);
        assert_eq!(of("main.rs"), Family::Code);
        assert_eq!(of("notes.txt"), Family::Plain);
        assert_eq!(Family::of(None, Some("Markdown")), Family::Markdown);
        assert_eq!(Family::of(None, None), Family::Plain);
    }

    #[test]
    fn a_string_asks_for_the_bare_path() {
        assert_eq!(
            at(Family::Script, "import a from './|';"),
            Context::Quoted {
                quote: '\'',
                import: true
            }
        );
        assert_eq!(
            at(Family::Code, "let s = \"|\";"),
            Context::Quoted {
                quote: '"',
                import: false
            }
        );
        assert_eq!(
            at(Family::Markup, "<img src=\"|\">"),
            Context::Quoted {
                quote: '"',
                import: false
            }
        );
    }

    #[test]
    fn an_apostrophe_without_its_pair_is_no_string() {
        assert_eq!(at(Family::Code, "fn f<'a>(x: &'a|) {}"), Context::Plain);
        assert_eq!(at(Family::Code, "// say \"|"), Context::Plain);
        assert_eq!(at(Family::Plain, "it's \"|\""), Context::Plain);
    }

    #[test]
    fn an_escaped_quote_does_not_close_the_string() {
        assert_eq!(
            at(Family::Script, "const s = \"a \\\"|\";"),
            Context::Quoted {
                quote: '"',
                import: false
            }
        );
    }

    #[test]
    fn an_import_without_quotes_brings_its_own() {
        assert_eq!(
            at(Family::Script, "import { a } from |"),
            Context::Import { quote: '\'' }
        );
        assert_eq!(
            at(Family::Script, "const a = require(|"),
            Context::Import { quote: '\'' }
        );
        assert_eq!(
            at(Family::Style, "@import |"),
            Context::Import { quote: '"' }
        );
        assert_eq!(at(Family::Script, "const from = |"), Context::Plain);
    }

    #[test]
    fn a_list_on_one_line_asks_for_quoted_paths() {
        assert_eq!(
            at(Family::Script, "const files = [|];"),
            Context::List { quote: '\'' }
        );
        assert_eq!(
            at(Family::Code, "let files = [|];"),
            Context::List { quote: '"' }
        );
        assert_eq!(
            at(Family::Script, "const f = [\"a.ts\", |];"),
            Context::List { quote: '"' }
        );
        // Not a list that is already closed, nor a call.
        assert_eq!(at(Family::Script, "const a = [1]; run(|)"), Context::Plain);
        assert_eq!(at(Family::Script, "run(|"), Context::Plain);
        // A string inside the list is still a string.
        assert_eq!(
            at(Family::Script, "const f = ['|'];"),
            Context::Quoted {
                quote: '\'',
                import: false
            }
        );
    }

    #[test]
    fn an_index_is_no_list() {
        assert_eq!(at(Family::Script, "const a = items[|];"), Context::Plain);
        assert_eq!(at(Family::Code, "let a = grid[0][|];"), Context::Plain);
        assert_eq!(
            at(Family::Script, "return [|];"),
            Context::List { quote: '\'' }
        );
    }

    #[test]
    fn a_list_over_several_lines_asks_for_a_quoted_path_to_a_line() {
        let list = "const files = [\n  \"a.ts\",\n|\n];";
        let Context::Rows(rows) = at_lines(Family::Script, list) else {
            panic!("a list over lines");
        };
        // The quote of the entries before it is the one it follows.
        assert_eq!((rows.quote, rows.indent.as_str()), ('"', "  "));
        let Context::Rows(rows) = at_lines(Family::Code, "let f = vec![\n|\n];") else {
            panic!("a list over lines");
        };
        assert_eq!(rows.quote, '"');
        // A block of code, or text in a string, is no list.
        assert_eq!(at_lines(Family::Script, "if (a) {\n|\n}"), Context::Plain);
        assert_eq!(
            at_lines(Family::Script, "const f = [\n  './|'\n];"),
            Context::Quoted {
                quote: '\'',
                import: false
            }
        );
        // Prose has no lists.
        assert_eq!(at_lines(Family::Plain, "[\n|\n]"), Context::Plain);
    }

    #[test]
    fn urls_and_link_destinations_are_bare() {
        assert_eq!(at(Family::Style, "a { background: url(|)"), Context::Bare);
        assert_eq!(at(Family::Markdown, "see [a](|)"), Context::Bare);
        assert_eq!(at(Family::Markdown, "see [a](<my |"), Context::Bare);
        assert_eq!(at(Family::Markdown, "see [a](x \"|"), Context::Link);
        assert_eq!(at(Family::Markdown, "just |text"), Context::Link);
    }
}
