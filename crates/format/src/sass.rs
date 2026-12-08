//! A formatter for the indented syntax of Sass.
//!
//! Nothing here reads a value or a selector. In this syntax the file is its indentation: a line
//! is a statement, and the lines indented more than it are what it holds. So the formatter keeps
//! the tree the indentation draws and writes it again with one indent unit for each level, the
//! trailing spaces taken off, the blank lines that run on cut to one, and the space after the
//! colon of a declaration made one. Lines that go on a statement, the inside of a comment and the
//! lines of a map or an argument list that is still open, keep how far they stand from the
//! statement that owns them, counted in the indent unit of the file. The result is the file with
//! other whitespace, which [`crate::biome`] checks like it does for the other stylesheets.

use crate::{Error, Options};

/// What a line that is more indented than the one before belongs to, when it does not nest.
struct Owner<'a> {
    /// The indentation of the owning line in the file.
    raw: &'a str,
    /// The indentation it is given in the result.
    margin: String,
    /// Whether the owner is a comment, whose deeper lines are its text.
    comment: bool,
}

/// Formats the Sass in `text`.
pub fn format(text: &str, options: &Options) -> Result<String, Error> {
    let unit = options.indent_unit();
    let mut lines: Vec<String> = Vec::new();
    // The indentation, in the file, of each level that is open.
    let mut levels: Vec<&str> = vec![""];
    // What one level adds in the file, known from the first line that nests.
    let mut file_unit: Option<&str> = None;
    let mut owner: Option<Owner> = None;
    // How many parentheses are open at the end of the lines so far.
    let mut open = 0usize;
    let mut blank = false;
    let mut offset = 0;
    for line in text.split('\n') {
        let at = offset;
        offset += line.len() + 1;
        let body = line.trim_end();
        let trimmed = body.trim_start();
        if trimmed.is_empty() {
            blank = true;
            continue;
        }
        let raw = &body[..body.len() - trimmed.len()];
        if blank && !lines.is_empty() {
            lines.push(String::new());
        }
        blank = false;
        let continues = owner.as_ref().is_some_and(|owner| {
            let inside = raw.len() > owner.raw.len() && raw.starts_with(owner.raw);
            (owner.comment && inside) || open > 0
        });
        if continues {
            let owner = owner.as_ref().expect("a line that continues has an owner");
            let margin = if raw.len() > owner.raw.len() && raw.starts_with(owner.raw) {
                let extra = &raw[owner.raw.len()..];
                // The first line of a map that nests is the first to show what a level is.
                if !owner.comment {
                    file_unit.get_or_insert(extra);
                }
                format!("{}{}", owner.margin, in_units(extra, file_unit, &unit))
            } else {
                owner.margin.clone()
            };
            let written = if owner.comment {
                trimmed.to_owned()
            } else {
                code(trimmed)
            };
            lines.push(format!("{margin}{written}"));
            if !owner.comment {
                open = (open + opened(trimmed)).saturating_sub(closed(trimmed));
            }
            continue;
        }
        let last = levels.last().copied().unwrap_or("");
        let depth = if raw == last {
            levels.len() - 1
        } else if let Some(step) = raw.strip_prefix(last) {
            file_unit.get_or_insert(step);
            levels.push(raw);
            levels.len() - 1
        } else if let Some(depth) = levels.iter().position(|level| *level == raw) {
            levels.truncate(depth + 1);
            depth
        } else {
            return Err(Error::syntax_at(
                text,
                at,
                "the indentation matches no line above",
            ));
        };
        let margin = unit.repeat(depth);
        let comment = trimmed.starts_with("//") || trimmed.starts_with("/*");
        if comment {
            open = 0;
            lines.push(format!("{margin}{trimmed}"));
        } else {
            lines.push(format!("{margin}{}", code(trimmed)));
            open = opened(trimmed).saturating_sub(closed(trimmed));
        }
        owner = Some(Owner {
            raw,
            margin,
            comment,
        });
    }
    if lines.is_empty() {
        return Ok(String::new());
    }
    lines.push(String::new());
    Ok(lines.join("\n"))
}

/// `extra`, the whitespace a line stands in beyond its owner, as the units of the file are
/// written in the result; what is not a whole unit is kept as it is.
fn in_units(extra: &str, file_unit: Option<&str>, unit: &str) -> String {
    let Some(file_unit) = file_unit.filter(|file_unit| !file_unit.is_empty()) else {
        return extra.to_owned();
    };
    let mut rest = extra;
    let mut written = String::new();
    while let Some(after) = rest.strip_prefix(file_unit) {
        written.push_str(unit);
        rest = after;
    }
    written.push_str(rest);
    written
}

/// A line of code with the spaces between its words made one, and the colon of a declaration
/// followed by one space. A line that is a selector is left as it is, apart from its spaces.
fn code(line: &str) -> String {
    spaced(&declaration(line))
}

/// `name:   value` written as `name: value`, and `name:value` too when it can be nothing but a
/// declaration: a variable or a custom property, or a value that starts like no pseudo-class
/// does. `a:hover` is a selector, and `color:red` cannot be told from one, so it stays.
fn declaration(line: &str) -> String {
    let Some(colon) = line.find(':') else {
        return line.to_owned();
    };
    let (name, value) = (&line[..colon], &line[colon + 1..]);
    let is_name = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '$' | '.'));
    if !is_name || value.trim().is_empty() {
        return line.to_owned();
    }
    let sure = name.starts_with('$')
        || name.starts_with("--")
        || value.starts_with(|c: char| {
            c.is_ascii_digit() || matches!(c, '$' | '#' | '"' | '\'' | '(' | '.' | '+')
        })
        || value
            .strip_prefix('-')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit() || c == '$'));
    if value.starts_with([' ', '\t']) || sure {
        format!("{name}: {}", value.trim_start())
    } else {
        line.to_owned()
    }
}

/// `line` with each run of spaces between words written as one space. Strings, comments and
/// what follows a `//` are kept as they are.
fn spaced(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.char_indices().peekable();
    let mut previous = ' ';
    while let Some((at, c)) = chars.next() {
        match c {
            '"' | '\'' => {
                out.push(c);
                while let Some((_, next)) = chars.next() {
                    out.push(next);
                    if next == '\\' {
                        if let Some((_, escaped)) = chars.next() {
                            out.push(escaped);
                        }
                    } else if next == c {
                        break;
                    }
                }
            }
            '/' if line[at..].starts_with("/*") => {
                let stop = line[at + 2..]
                    .find("*/")
                    .map_or(line.len(), |end| at + 2 + end + 2);
                out.push_str(&line[at..stop]);
                while chars.peek().is_some_and(|(next, _)| *next < stop) {
                    chars.next();
                }
            }
            '/' if line[at..].starts_with("//") && previous.is_whitespace() => {
                out.push_str(&line[at..]);
                break;
            }
            ' ' | '\t' => {
                while chars
                    .peek()
                    .is_some_and(|(_, next)| matches!(next, ' ' | '\t'))
                {
                    chars.next();
                }
                // The spaces before a trailing comment are the writer's to align.
                if line[at..].trim_start().starts_with("//") {
                    out.push_str(
                        &line[at..at + (line[at..].len() - line[at..].trim_start().len())],
                    );
                } else {
                    out.push(' ');
                }
            }
            _ => out.push(c),
        }
        previous = c;
    }
    out
}

/// How many parentheses `line` opens, and how many it closes, outside strings and comments.
fn counts(line: &str) -> (usize, usize) {
    let (mut opened, mut closed) = (0, 0);
    let mut chars = line.char_indices().peekable();
    let mut previous = ' ';
    while let Some((at, c)) = chars.next() {
        match c {
            '"' | '\'' => {
                while let Some((_, next)) = chars.next() {
                    if next == '\\' {
                        chars.next();
                    } else if next == c {
                        break;
                    }
                }
            }
            '/' if line[at..].starts_with("/*") => match line[at + 2..].find("*/") {
                Some(end) => {
                    let stop = at + 2 + end + 2;
                    while chars.peek().is_some_and(|(next, _)| *next < stop) {
                        chars.next();
                    }
                }
                None => break,
            },
            // A `//` after a space starts a comment; the one in `url(http://…)` does not.
            '/' if line[at..].starts_with("//") && previous.is_whitespace() => break,
            '(' => opened += 1,
            ')' => closed += 1,
            _ => {}
        }
        previous = c;
    }
    (opened, closed)
}

fn opened(line: &str) -> usize {
    counts(line).0
}

fn closed(line: &str) -> usize {
    counts(line).1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str) -> String {
        format(text, &Options::default()).expect("a file that formats")
    }

    #[test]
    fn levels_are_written_with_the_indent_unit() {
        let text = "a\n    b\n        color:red\n    c\n        margin:   0\n";
        assert_eq!(run(text), "a\n  b\n    color:red\n  c\n    margin: 0\n");
    }

    #[test]
    fn tabs_become_the_unit_and_spaces_at_the_end_go() {
        let text = "a  \n\tcolor: red   \n\tb\n\t\tmargin: 0\n";
        assert_eq!(run(text), "a\n  color: red\n  b\n    margin: 0\n");
    }

    #[test]
    fn blank_lines_are_cut_to_one_and_the_file_ends_with_one_newline() {
        let text = "\n\n$a: 1\n\n\n\na\n  color: red\n\n\n";
        assert_eq!(run(text), "$a: 1\n\na\n  color: red\n");
        assert_eq!(run(""), "");
        assert_eq!(run("\n\n"), "");
    }

    #[test]
    fn a_declaration_has_one_space_after_its_colon() {
        let text = "a\n  color:    red\n  $x:\t2\n  --gap:   1px\n  &:hover\n    color: blue\n  a:hover\n    top: 0\n";
        assert_eq!(
            run(text),
            "a\n  color: red\n  $x: 2\n  --gap: 1px\n  &:hover\n    color: blue\n  a:hover\n    top: 0\n"
        );
    }

    #[test]
    fn a_colon_that_can_only_be_a_declaration_gets_its_space() {
        let text = "a
  margin:0   auto
  $x:$y
  --c:red
  width:calc(1px)
  top:-1px
  color:red
  &:hover
    left:.5em
";
        assert_eq!(
            run(text),
            "a
  margin: 0 auto
  $x: $y
  --c: red
  width:calc(1px)
  top: -1px
  color:red
  &:hover
    left: .5em
"
        );
    }

    #[test]
    fn runs_of_spaces_are_one_except_in_strings_and_comments() {
        let text = "a   >   b
  content:  \"a   b\"   '  '
  margin:  1px    2px   // keep   this
  /* a   b */   top: 0
";
        assert_eq!(
            run(text),
            "a > b
  content: \"a   b\" '  '
  margin: 1px 2px   // keep   this
  /* a   b */   top: 0
"
        );
    }

    #[test]
    fn a_comment_keeps_its_text_where_it_stands_to_the_comment() {
        let text = "a\n    // one\n        two\n          three\n    color: red\n/*\n   * text\n   */\nb\n  top: 0\n";
        assert_eq!(
            run(text),
            "a\n  // one\n    two\n      three\n  color: red\n/*\n   * text\n   */\nb\n  top: 0\n"
        );
    }

    #[test]
    fn a_map_that_is_open_keeps_its_lines_apart_from_the_variable() {
        let text = "$map: (\n    a: 1,\n    b: (\n        c: 2\n    )\n)\na\n    color: red\n";
        assert_eq!(
            run(text),
            "$map: (\n  a: 1,\n  b: (\n    c: 2\n  )\n)\na\n  color: red\n"
        );
    }

    #[test]
    fn slashes_in_a_url_and_parentheses_in_strings_do_not_open_a_comment_or_a_map() {
        let text = "a\n    background: url(http://example.com/a.png)\n    content: \"(\"\n    b\n        top: 0\n";
        assert_eq!(
            run(text),
            "a\n  background: url(http://example.com/a.png)\n  content: \"(\"\n  b\n    top: 0\n"
        );
    }

    #[test]
    fn selectors_of_a_list_stay_at_their_level() {
        let text = "a,
    b
  color: red
";
        // `b` is deeper than `a,`, so it is nested in it, which Sass reads like this too.
        assert!(format(text, &Options::default()).is_err());
        let text = "a,
b
    color: red
";
        assert_eq!(
            run(text),
            "a,
b
  color: red
"
        );
    }

    #[test]
    fn an_indentation_that_matches_no_line_above_is_an_error() {
        let text = "a\n    b\n  c\n";
        let error = format(text, &Options::default()).unwrap_err();
        assert!(error.to_string().contains("indentation"), "{error}");
    }

    #[test]
    fn formatting_twice_changes_nothing() {
        let text = "@use \"sass:math\"\n\n=card($pad: 1rem)\n    padding: $pad\n    &:hover\n      color:red\n\n.a\n\t+card(2rem)\n\t// note\n\t\tmore\n\t.b\n\t\tmargin:0 auto\n";
        let once = run(text);
        assert_eq!(run(&once), once);
    }
}
