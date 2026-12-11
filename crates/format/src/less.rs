//! A Less formatter.
//!
//! Biome reads SCSS and not Less, and the two differ where it matters: mixins with `;` between
//! their arguments, guards, `@var` everywhere, `.mixin();` calls, escapes and merges. This
//! formatter does not read the values at all. It reads a file as blocks of statements, which
//! is all Less has in common with CSS, and writes it again with one statement to a line,
//! indented by how deep the blocks nest; it spaces what is spaced in every style of CSS
//! (colons, commas, combinators, `!important`) and leaves everything else as it was written.
//! What a value says is never rewritten, so the result is the file with other whitespace,
//! which [`crate::biome`] checks.

use crate::text::ends_with_ignore_case;
use crate::{Error, Options};

/// How deep blocks may nest.
const MAX_DEPTH: usize = 100;

/// What stands in a block.
enum Node {
    /// A comment of its own, `/* ... */` or `// ...`.
    Comment(String),
    /// A declaration, a variable, a mixin call or an at-rule without a block.
    Statement(String),
    /// A rule: what is before the `{`, and what is inside.
    Block(String, Vec<Entry>),
}

/// A node, and how it was set apart from the one before.
struct Entry {
    node: Node,
    /// Whether a blank line stood in front of it.
    blank_before: bool,
    /// A comment that followed it on its line.
    trailing: Option<String>,
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn fail(&self, message: &str) -> Error {
        Error::syntax_at(self.text, self.at, message)
    }

    /// Takes a string, `"..."` or `'...'`, whole.
    fn string(&mut self, out: &mut String) -> Result<(), Error> {
        let quote = self.rest().as_bytes()[0];
        let bytes = self.text.as_bytes();
        let mut end = self.at + 1;
        while end < bytes.len() && bytes[end] != quote {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        if end >= bytes.len() {
            return Err(self.fail("the string is not closed"));
        }
        out.push_str(&self.text[self.at..=end]);
        self.at = end + 1;
        Ok(())
    }

    /// Takes from here to the end of what opens with `open` here, which `close` ends,
    /// whole: `@{name}`, `{...}` in arguments, or the end of a comment.
    fn through(&mut self, close: &str, out: &mut String) -> Result<(), Error> {
        match self.rest().find(close) {
            Some(end) => {
                let end = self.at + end + close.len();
                out.push_str(&self.text[self.at..end]);
                self.at = end;
                Ok(())
            }
            None => Err(self.fail("it is not closed")),
        }
    }

    /// The rest of the block, up to the `}` that ends it.
    fn block(&mut self, depth: usize) -> Result<Vec<Entry>, Error> {
        if depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        let mut entries: Vec<Entry> = Vec::new();
        let mut buffer = String::new();
        // Line breaks since the last thing ended, and as many when the buffer began.
        let mut breaks = 0;
        let mut began = 0;
        let mut parens = 0_usize;
        loop {
            let Some(ch) = self.peek() else {
                if depth > 0 {
                    return Err(self.fail("a block is not closed"));
                }
                flush(&mut buffer, &mut entries, began);
                return Ok(entries);
            };
            let pending = !buffer.trim().is_empty();
            match ch {
                _ if ch.is_whitespace() => {
                    if ch == '\n' && !pending {
                        breaks += 1;
                    }
                    if pending || !buffer.is_empty() {
                        buffer.push(ch);
                    }
                    self.at += ch.len_utf8();
                }
                '"' | '\'' => {
                    if !pending {
                        began = breaks;
                    }
                    self.string(&mut buffer)?;
                }
                '`' => return Err(self.fail("JavaScript in a stylesheet is not formatted")),
                '/' if self.rest().starts_with("/*") || self.rest().starts_with("//") => {
                    self.comment(&mut entries, &mut buffer, &mut breaks, pending)?;
                }
                '@' | '#' if self.rest()[1..].starts_with('{') => {
                    if !pending {
                        began = breaks;
                    }
                    self.through("}", &mut buffer)?;
                }
                '(' | '[' => {
                    if !pending {
                        began = breaks;
                    }
                    buffer.push(ch);
                    self.at += 1;
                    let url =
                        ch == '(' && ends_with_ignore_case(buffer.trim_end_matches('('), "url");
                    if !(url && self.url(&mut buffer)?) {
                        parens += 1;
                    }
                }
                ')' | ']' => {
                    parens = parens.saturating_sub(1);
                    buffer.push(ch);
                    self.at += 1;
                }
                '{' if parens > 0 => self.through("}", &mut buffer)?,
                ';' if parens == 0 => {
                    self.at += 1;
                    flush(&mut buffer, &mut entries, began);
                    breaks = 0;
                }
                '{' => {
                    self.at += 1;
                    let head = std::mem::take(&mut buffer);
                    let children = self.block(depth + 1)?;
                    entries.push(Entry {
                        node: Node::Block(head, children),
                        blank_before: began >= 2 && !entries.is_empty(),
                        trailing: None,
                    });
                    breaks = 0;
                }
                '}' if parens == 0 => {
                    if depth == 0 {
                        return Err(self.fail("a `}` closes nothing"));
                    }
                    self.at += 1;
                    flush(&mut buffer, &mut entries, began);
                    return Ok(entries);
                }
                _ => {
                    if !pending {
                        began = breaks;
                    }
                    buffer.push(ch);
                    self.at += ch.len_utf8();
                }
            }
        }
    }

    /// Takes the comment that is here, which is a comment of its own, or a part of the
    /// statement that has begun.
    fn comment(
        &mut self,
        entries: &mut Vec<Entry>,
        buffer: &mut String,
        breaks: &mut usize,
        pending: bool,
    ) -> Result<(), Error> {
        let comment = if self.rest().starts_with("/*") {
            let mut comment = String::new();
            self.through("*/", &mut comment)?;
            comment
        } else {
            let end = self.rest().find('\n').unwrap_or(self.rest().len());
            let comment = self.rest()[..end].trim_end().to_owned();
            self.at += end;
            comment
        };
        if !pending {
            place_comment(entries, comment, *breaks);
            *breaks = 0;
        } else if comment.starts_with("//") {
            // In a list of selectors it stays where it is; anywhere else it is refused.
            buffer.push_str(&comment);
            buffer.push('\n');
        } else {
            buffer.push_str(&comment);
        }
        Ok(())
    }

    /// The content of `url(` up to its `)`, which is taken whole when it is not a string, as
    /// it may have anything in it; whether it was taken.
    fn url(&mut self, out: &mut String) -> Result<bool, Error> {
        if matches!(self.rest().trim_start().chars().next(), Some('"' | '\'')) {
            return Ok(false);
        }
        let end = self
            .rest()
            .find(')')
            .ok_or_else(|| self.fail("`url(` is not closed"))?;
        out.push_str(&self.rest()[..=end]);
        self.at += end + 1;
        Ok(true)
    }
}

/// Makes the text in `buffer` a statement, if there is any.
fn flush(buffer: &mut String, entries: &mut Vec<Entry>, began: usize) {
    let text = std::mem::take(buffer);
    if !text.trim().is_empty() {
        entries.push(Entry {
            node: Node::Statement(text),
            blank_before: began >= 2 && !entries.is_empty(),
            trailing: None,
        });
    }
}

/// Puts a comment where it belongs: after what ended on its line, or on a line of its own.
fn place_comment(entries: &mut Vec<Entry>, comment: String, breaks: usize) {
    match entries.last_mut() {
        Some(last) if breaks == 0 && last.trailing.is_none() && !comment.contains('\n') => {
            last.trailing = Some(comment);
        }
        _ => entries.push(Entry {
            node: Node::Comment(comment),
            blank_before: breaks >= 2 && !entries.is_empty(),
            trailing: None,
        }),
    }
}

/// How many times the length of the text its result may be. Indentation makes a result longer, and
/// a deeply nested file of short statements more so: the result of a few megabytes of text can
/// be gigabytes, which is not text anyone formats.
const MAX_GROWTH: usize = 8;

/// The length a result may always have, for the small texts that grow more than that.
const MIN_LIMIT: usize = 1024 * 1024;

/// Formats the Less in `text`.
pub fn format(text: &str, options: &Options) -> Result<String, Error> {
    let mut reader = Reader { text, at: 0 };
    let entries = reader.block(0)?;
    if let Some(statement) = misplaced_comment(&entries) {
        let at = text.find(statement).unwrap_or(0);
        return Err(Error::syntax_at(
            text,
            at,
            "a comment in the middle of a statement",
        ));
    }
    let mut out = String::new();
    let limit = text.len().saturating_mul(MAX_GROWTH).max(MIN_LIMIT);
    print(&entries, 0, &options.indent_unit(), limit, &mut out)?;
    Ok(out)
}

fn print(
    entries: &[Entry],
    depth: usize,
    unit: &str,
    limit: usize,
    out: &mut String,
) -> Result<(), Error> {
    let margin = unit.repeat(depth);
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 && entry.blank_before {
            out.push('\n');
        }
        match &entry.node {
            Node::Comment(comment) => {
                out.push_str(&margin);
                out.push_str(comment);
            }
            Node::Statement(statement) => {
                out.push_str(&statement_text(statement, &margin, unit));
            }
            Node::Block(head, children) => {
                let head = head_text(head, &margin);
                out.push_str(&margin);
                out.push_str(&head);
                // A comment that ends the head would take the brace with it.
                if head.lines().last().is_some_and(|line| line.contains(" //")) {
                    out.push('\n');
                    out.push_str(&margin);
                    out.push('{');
                } else {
                    out.push_str(" {");
                }
                out.push('\n');
                print(children, depth + 1, unit, limit, out)?;
                out.push_str(&margin);
                out.push('}');
            }
        }
        if let Some(trailing) = &entry.trailing {
            out.push(' ');
            out.push_str(trailing);
        }
        out.push('\n');
        if out.len() > limit {
            return Err(Error::TooLarge);
        }
    }
    Ok(())
}

/// The first statement that has a `//` comment in it, which only a list of selectors may.
fn misplaced_comment(entries: &[Entry]) -> Option<&str> {
    entries.iter().find_map(|entry| match &entry.node {
        Node::Statement(text) if collapse(text).contains('\n') => Some(text.trim()),
        Node::Block(_, children) => misplaced_comment(children),
        _ => None,
    })
}

/// Splits `text` at the commas that are not inside parentheses, brackets, strings and
/// interpolations.
fn split_commas(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start, mut quote) = (0_usize, 0, None);
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        match (quote, byte) {
            (Some(_), b'\\') => at += 1,
            (Some(q), b) if b == q => quote = None,
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'(' | b'[' | b'{') => depth += 1,
            (None, b')' | b']' | b'}') => depth = depth.saturating_sub(1),
            (None, b',') if depth == 0 => {
                parts.push(&text[start..at]);
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&text[start..]);
    parts
}

/// `text` with each run of white space, outside strings and comments, a single space.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    let mut space = false;
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == '\\' {
                out.extend(chars.next());
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(ch);
        match ch {
            '"' | '\'' => quote = Some(ch),
            // What is in `url(` that is not a string is not read.
            '(' if ends_with_ignore_case(&out, "url(")
                && !matches!(
                    chars.clone().find(|next| !next.is_whitespace()),
                    Some('"' | '\'')
                ) =>
            {
                for next in chars.by_ref() {
                    out.push(next);
                    if next == ')' {
                        break;
                    }
                }
            }
            // A line comment ends the line it is on.
            '/' if chars.peek() == Some(&'/') => {
                for next in chars.by_ref() {
                    if next == '\n' {
                        break;
                    }
                    out.push(next);
                }
                out.push('\n');
                space = false;
            }
            '/' if chars.peek() == Some(&'*') => {
                // A comment is left as it is.
                let mut rest = String::new();
                for next in chars.by_ref() {
                    rest.push(next);
                    if rest.ends_with("*/") {
                        break;
                    }
                }
                out.push_str(&rest);
            }
            _ => {}
        }
    }
    out
}

/// The head of a rule: the selectors one to a line, combinators spaced, at-rules as they are.
/// A comment that follows a selector's comma stays after it.
fn head_text(head: &str, margin: &str) -> String {
    let head = collapse(head);
    if ["@media", "@supports", "@container"]
        .iter()
        .any(|query| head.starts_with(query))
    {
        return features(&head);
    }
    if head.starts_with('@') || head.ends_with(':') {
        return head;
    }
    let head = if head.starts_with(['.', '#']) {
        arguments(&head)
    } else {
        head
    };
    let head = guard(&head);
    let mut out = String::new();
    for (index, piece) in split_commas(&head).into_iter().enumerate() {
        let mut piece = piece.trim_start_matches(' ');
        let mut comment = None;
        if piece.starts_with("//") {
            let (line, rest) = piece.split_once('\n').unwrap_or((piece, ""));
            comment = Some(line);
            piece = rest;
        }
        if index > 0 {
            out.push(',');
            if let Some(comment) = comment {
                out.push(' ');
                out.push_str(comment);
            }
            out.push('\n');
            out.push_str(margin);
        }
        out.push_str(&combinators(piece.trim()));
    }
    out
}

/// The guard of a mixin or a rule, `when (@a>0)`, with a space on each side of its comparisons.
/// What stands before `when` is left as it is.
fn guard(head: &str) -> String {
    let Some(at) = head.find(" when ") else {
        return head.to_owned();
    };
    let (before, tail) = head.split_at(at);
    let mut out = String::with_capacity(head.len() + 4);
    out.push_str(before);
    let mut quote = None;
    let mut chars = tail.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == '\\' {
                out.extend(chars.next());
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            '<' | '>' | '=' => {
                let mut operator = String::from(ch);
                while let Some(next) = chars.next_if(|next| matches!(next, '<' | '>' | '=')) {
                    operator.push(next);
                }
                let spaced = out.ends_with(' ');
                if !spaced {
                    out.push(' ');
                }
                out.push_str(&operator);
                if chars.peek() != Some(&' ') {
                    out.push(' ');
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// A selector with a space on each side of its `>`, `+` and `~` combinators.
fn combinators(selector: &str) -> String {
    let mut out = String::with_capacity(selector.len() + 4);
    let (mut depth, mut quote) = (0_usize, None);
    let mut chars = selector.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == '\\' {
                out.extend(chars.next());
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            // A comment is left as it is.
            '/' if chars.peek() == Some(&'/') => {
                out.push(ch);
                for next in chars.by_ref() {
                    out.push(next);
                    if next == '\n' {
                        break;
                    }
                }
            }
            '(' | '[' => {
                depth += 1;
                out.push(ch);
            }
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                out.push(ch);
            }
            '>' | '+' | '~' if depth == 0 && chars.peek() != Some(&'"') => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push(ch);
                if chars.peek().is_some_and(|next| *next != ' ') {
                    out.push(' ');
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

/// A statement, ending with a semicolon: `name: value` spaced the way declarations are, a
/// list of values in a property that has several broken over lines.
fn statement_text(statement: &str, margin: &str, unit: &str) -> String {
    let text = collapse(statement);
    let (name, value) = match declaration(&text) {
        Some((name, value)) => (name, value),
        None if text.starts_with(['.', '#']) => {
            return format!("{margin}{};", arguments(&values(&text)));
        }
        None => return format!("{margin}{};", values(&text)),
    };
    let value = values(value);
    let items = split_commas(&value);
    // Several values to a property that are made of several words are one to a line.
    let breaks = items.len() > 1
        && !name.starts_with('$')
        && !name.starts_with("--")
        && items.iter().any(|item| has_space(item.trim()));
    if breaks {
        let inner = format!("{margin}{unit}");
        let lines: Vec<String> = items
            .iter()
            .map(|item| format!("{inner}{}", item.trim()))
            .collect();
        format!("{margin}{name}:\n{};", lines.join(",\n"))
    } else {
        format!("{margin}{name}: {value};")
    }
}

/// Whether `item` has a space that is not inside parentheses or a string.
fn has_space(item: &str) -> bool {
    let (mut depth, mut quote) = (0_usize, None);
    let mut chars = item.chars();
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(open), ch) if ch == open => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = depth.saturating_sub(1),
            (None, ' ') if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// `text` without what is in `@{...}`, which a name may have in it.
fn without_interpolation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '@' && chars.peek() == Some(&'{') {
            for inside in chars.by_ref() {
                if inside == '}' {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// `text` with the arguments of a mixin spaced as Prettier spaces them: a space after each `;`
/// and after the colon of a variable that has a default.
fn arguments(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    let (mut depth, mut quote) = (0_usize, None);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == '\\' {
                out.extend(chars.next());
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        out.push(ch);
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' if depth > 0 && chars.peek().is_some_and(|next| *next != ' ') => out.push(' '),
            ':' if depth > 0
                && chars.peek().is_some_and(|next| *next != ' ')
                && is_variable_before(&out[..out.len() - 1]) =>
            {
                out.push(' ');
            }
            _ => {}
        }
    }
    out
}

/// Whether the name that ends `before` is a variable: it starts with `@` after a bracket, a
/// semicolon, a comma or a space.
fn is_variable_before(before: &str) -> bool {
    let name_start = before
        .rfind(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '-' | '_' | '@')))
        .map_or(0, |at| at + 1);
    before[name_start..].starts_with('@')
}

/// `head` of a query with the colons of its features followed by a space.
fn features(head: &str) -> String {
    let mut out = String::with_capacity(head.len() + 4);
    let (mut depth, mut quote) = (0_usize, None);
    let mut chars = head.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(open) = quote {
            out.push(ch);
            if ch == '\\' {
                out.extend(chars.next());
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        out.push(ch);
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ':' if depth > 0 && chars.peek().is_some_and(|next| *next != ' ') => out.push(' '),
            _ => {}
        }
    }
    out
}

/// The name and the value of a declaration or a variable, if `text` is one: a name made of
/// letters, digits, dashes and `@`, `$` or `--` in front, a colon, and what follows.
fn declaration(text: &str) -> Option<(&str, &str)> {
    let colon = text.find(':')?;
    let name = text[..colon].trim_end();
    let plain = !name.is_empty()
        && without_interpolation(name)
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '@' | '$' | '*' | '+'));
    let value = text[colon + 1..].trim_start();
    // `a:hover` and `&:extend(...)` are selectors, and `::` belongs to a pseudo-element.
    (plain && !value.starts_with(':') && !value.is_empty()).then_some((name, value))
}

/// A value with its commas followed by a space, its `!important` spaced and its numbers as
/// short as they go.
fn values(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(value.len());
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        match ch {
            '"' | '\'' => {
                let end = string_end(&chars, at);
                out.extend(&chars[at..end]);
                at = end;
                continue;
            }
            '(' if ends_with_ignore_case(&out, "url")
                && !matches!(
                    chars[at + 1..].iter().find(|c| !c.is_whitespace()),
                    Some('"' | '\'')
                ) =>
            {
                let end = chars[at..]
                    .iter()
                    .position(|c| *c == ')')
                    .map_or(chars.len(), |end| at + end + 1);
                out.extend(&chars[at..end]);
                at = end;
                continue;
            }
            ',' => {
                while out.ends_with(' ') {
                    out.pop();
                }
                out.push(',');
                if chars.get(at + 1).is_some_and(|next| *next != ' ') {
                    out.push(' ');
                }
            }
            '!' => {
                if !out.is_empty() && !out.ends_with([' ', '(']) {
                    out.push(' ');
                }
                out.push('!');
                while chars.get(at + 1) == Some(&' ') {
                    at += 1;
                }
            }
            '0'..='9' | '.' if starts_number(&chars, at, &out) => {
                let end = number_end(&chars, at);
                out.push_str(&short_number(&chars[at..end].iter().collect::<String>()));
                at = end;
                continue;
            }
            _ => out.push(ch),
        }
        at += 1;
    }
    out
}

/// Where the string that begins at `at` ends.
fn string_end(chars: &[char], at: usize) -> usize {
    let mut end = at + 1;
    while end < chars.len() && chars[end] != chars[at] {
        end += if chars[end] == '\\' { 2 } else { 1 };
    }
    (end + 1).min(chars.len())
}

/// Whether a number begins at `at`, where nothing a name or a color is made of is in front.
fn starts_number(chars: &[char], at: usize, out: &str) -> bool {
    let before = out.chars().next_back();
    let boundary = before
        .is_none_or(|before| matches!(before, ' ' | '(' | ',' | '/' | '*' | '+' | '-'))
        && !out.ends_with(|c: char| c.is_alphanumeric());
    let dot_first = chars[at] == '.';
    let digit_next = chars
        .get(at + usize::from(dot_first))
        .is_some_and(char::is_ascii_digit);
    let after_sign = matches!(before, Some('+' | '-'))
        && out
            .chars()
            .rev()
            .nth(1)
            .is_some_and(|c| c.is_alphanumeric() || c == '@' || c == '_' || c == '-');
    boundary && digit_next && !after_sign
}

/// Where the digits of the number that begins at `at` end.
fn number_end(chars: &[char], at: usize) -> usize {
    let mut end = at;
    while chars.get(end).is_some_and(char::is_ascii_digit) {
        end += 1;
    }
    if chars.get(end) == Some(&'.') && chars.get(end + 1).is_some_and(char::is_ascii_digit) {
        end += 1;
        while chars.get(end).is_some_and(char::is_ascii_digit) {
            end += 1;
        }
    }
    end
}

/// `number` without the zeros that add nothing: `.50` is `0.5` and `1.0` is `1`. Numbers that go
/// on into a name, a second point or an exponent are not touched.
fn short_number(number: &str) -> String {
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let fraction = fraction.trim_end_matches('0');
    let whole = if whole.is_empty() { "0" } else { whole };
    if fraction.is_empty() {
        whole.to_owned()
    } else {
        format!("{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests;
