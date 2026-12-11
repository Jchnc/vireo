//! Snippet text read into a tree.
//!
//! The grammar is the one of language server snippets, which is also the one
//! of Visual Studio Code's user snippets:
//!
//! ```text
//! tabstop     ::= '$' int | '${' int '}' | '${' int transform '}'
//! placeholder ::= '${' int ':' any '}'
//! choice      ::= '${' int '|' text (',' text)* '|}'
//! variable    ::= '$' name | '${' name '}' | '${' name ':' any '}'
//!               | '${' name transform '}'
//! transform   ::= '/' regex '/' format '/' options
//! ```
//!
//! `\$`, `\}` and `\\` are the escapes of text; a choice also has `\,` and
//! `\|`. Anything that does not read as one of the forms above is text, so
//! no input is an error and an unfinished `${1:foo` stays as typed.

/// Deepest nesting of placeholders that is read; deeper ones are text.
const MAX_DEPTH: usize = 24;

/// How many characters are looked at for each one of the source, counting those looked at again
/// after an opening that did not close. A snippet that needs more is not one anybody wrote, and
/// what is left of it is text, so that unclosed openings cannot make reading take for ever.
const WORK_PER_CHAR: usize = 32;

/// What is looked at at the least, so that a short snippet is never cut.
const MIN_WORK: usize = 4096;

/// One piece of a snippet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    /// Text that is inserted as it is.
    Text(String),
    /// `$1` or `${1}`: a place to type.
    Tabstop(u32),
    /// `${1:default}`: a place to type, with text already in it.
    Placeholder(u32, Vec<Node>),
    /// `${1|one,two|}`: a place to type, where one of the options goes.
    Choice(u32, Vec<String>),
    /// `$NAME`, `${NAME}`, `${NAME:default}` or `${NAME/regex/format/options}`.
    Variable {
        name: String,
        default: Option<Vec<Node>>,
        transform: Option<RawTransform>,
    },
}

/// The three parts of `/regex/format/options`, as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RawTransform {
    pub regex: String,
    pub format: String,
    pub options: String,
}

/// Reads `source`; never fails.
pub(super) fn parse(source: &str) -> Vec<Node> {
    let chars: Vec<char> = source.chars().collect();
    let work = chars.len().saturating_mul(WORK_PER_CHAR).max(MIN_WORK);
    Parser { chars, at: 0, work }.nodes(0, false)
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// Characters that may still be looked at before the rest is taken as text.
    work: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += 1;
        }
        found
    }

    /// Reads until the end, or until an unescaped `}` when `nested`, which
    /// is left unread.
    fn nodes(&mut self, depth: usize, nested: bool) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            self.work = self.work.saturating_sub(1);
            match c {
                '}' if nested => break,
                '\\' => {
                    self.at += 1;
                    match self.peek() {
                        Some(escaped @ ('$' | '}' | '\\')) => {
                            text.push(escaped);
                            self.at += 1;
                        }
                        _ => text.push('\\'),
                    }
                }
                '$' => {
                    let start = self.at;
                    self.at += 1;
                    if let Some(node) = self.dollar(depth) {
                        if !text.is_empty() {
                            nodes.push(Node::Text(std::mem::take(&mut text)));
                        }
                        nodes.push(node);
                    } else {
                        // Not a form of the grammar: the `$` is text.
                        self.at = start + 1;
                        text.push('$');
                    }
                }
                c => {
                    text.push(c);
                    self.at += 1;
                }
            }
        }
        if !text.is_empty() {
            nodes.push(Node::Text(text));
        }
        nodes
    }

    /// What follows a `$`; `None` leaves the position undefined.
    fn dollar(&mut self, depth: usize) -> Option<Node> {
        if depth > MAX_DEPTH || self.work == 0 {
            return None;
        }
        if let Some(index) = self.number() {
            return Some(Node::Tabstop(index));
        }
        if let Some(name) = self.name() {
            return Some(Node::Variable {
                name,
                default: None,
                transform: None,
            });
        }
        if !self.eat('{') {
            return None;
        }
        if let Some(index) = self.number() {
            return self.braced_tabstop(index, depth);
        }
        let name = self.name()?;
        self.braced_variable(name, depth)
    }

    /// The rest of `${1`.
    fn braced_tabstop(&mut self, index: u32, depth: usize) -> Option<Node> {
        match self.peek()? {
            '}' => {
                self.at += 1;
                Some(Node::Tabstop(index))
            }
            ':' => {
                self.at += 1;
                let children = self.nodes(depth + 1, true);
                self.eat('}').then_some(Node::Placeholder(index, children))
            }
            '|' => {
                self.at += 1;
                self.options().map(|options| Node::Choice(index, options))
            }
            // A transform of a mirror is not applied: the mirror repeats.
            '/' => {
                self.transform()?;
                self.eat('}').then_some(Node::Tabstop(index))
            }
            _ => None,
        }
    }

    /// The rest of `${NAME`.
    fn braced_variable(&mut self, name: String, depth: usize) -> Option<Node> {
        let (default, transform) = match self.peek()? {
            '}' => (None, None),
            ':' => {
                self.at += 1;
                (Some(self.nodes(depth + 1, true)), None)
            }
            '/' => (None, Some(self.transform()?)),
            _ => return None,
        };
        self.eat('}').then_some(Node::Variable {
            name,
            default,
            transform,
        })
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        let digits: String = self.chars[start..self.at].iter().collect();
        let number = digits.parse().ok();
        if number.is_none() {
            self.at = start;
        }
        number
    }

    fn name(&mut self) -> Option<String> {
        let start = self.at;
        if !self
            .peek()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        {
            return None;
        }
        while self
            .peek()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            self.at += 1;
        }
        Some(self.chars[start..self.at].iter().collect())
    }

    /// The options of a choice, after its first `|`, up to and including the
    /// closing `|}`.
    fn options(&mut self) -> Option<Vec<String>> {
        let mut options = vec![String::new()];
        loop {
            let c = self.peek()?;
            self.at += 1;
            self.work = self.work.checked_sub(1)?;
            let option = options.last_mut()?;
            match c {
                '|' if self.eat('}') => return Some(options),
                ',' => options.push(String::new()),
                '\\' => match self.peek() {
                    Some(escaped @ (',' | '|' | '\\' | '$' | '}')) => {
                        option.push(escaped);
                        self.at += 1;
                    }
                    _ => option.push('\\'),
                },
                c => option.push(c),
            }
        }
    }

    /// `/regex/format/options`, up to the `}` that closes it, which is left
    /// unread.
    fn transform(&mut self) -> Option<RawTransform> {
        if !self.eat('/') {
            return None;
        }
        let regex = self.until_slash(false)?;
        let format = self.until_slash(true)?;
        let mut options = String::new();
        while let Some(option) = self.peek().filter(char::is_ascii_alphabetic) {
            options.push(option);
            self.at += 1;
        }
        Some(RawTransform {
            regex,
            format,
            options,
        })
    }

    /// Text up to an unescaped `/`, which is read too. `\/` is a plain `/`;
    /// other escapes stay for the regular expression or the format to read.
    /// A format has `${...}` groups, whose slashes (as in `${1:/upcase}`) are
    /// not its end.
    fn until_slash(&mut self, format: bool) -> Option<String> {
        let mut out = String::new();
        let mut braces = 0_usize;
        loop {
            let c = self.peek()?;
            self.at += 1;
            self.work = self.work.checked_sub(1)?;
            match c {
                '/' if braces == 0 => return Some(out),
                '\\' => {
                    let escaped = self.peek()?;
                    self.at += 1;
                    if escaped != '/' {
                        out.push('\\');
                    }
                    out.push(escaped);
                }
                '$' if format && self.peek() == Some('{') => {
                    self.at += 1;
                    braces += 1;
                    out.push_str("${");
                }
                '}' if braces > 0 => {
                    braces -= 1;
                    out.push(c);
                }
                c => out.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Node {
        Node::Text(text.to_owned())
    }

    fn variable(name: &str) -> Node {
        Node::Variable {
            name: name.to_owned(),
            default: None,
            transform: None,
        }
    }

    #[test]
    fn openings_that_never_close_are_read_in_a_short_time() {
        let source = "${1:".repeat(200);
        let nodes = parse(&source);
        assert_eq!(nodes.len(), 1);
        for opening in ["${1|a", "${X/a"] {
            let source = opening.repeat(20_000);
            assert!(parse(&source).len() < 20_000, "{opening}");
        }
    }

    #[test]
    fn a_snippet_that_is_written_properly_is_not_cut() {
        let source = "${1:${2:${3:a}}} ".repeat(500);
        let nodes = parse(&source);
        assert!(
            nodes
                .iter()
                .all(|node| !matches!(node, Node::Text(text) if text.contains('$')))
        );
    }

    #[test]
    fn plain_text_is_one_node() {
        assert_eq!(parse("fn main() {}"), [text("fn main() {}")]);
        assert_eq!(parse(""), Vec::<Node>::new());
        assert_eq!(parse("é ñ 😀"), [text("é ñ 😀")]);
    }

    #[test]
    fn tabstops_with_and_without_braces() {
        assert_eq!(
            parse("a$1b${2}c$0"),
            [
                text("a"),
                Node::Tabstop(1),
                text("b"),
                Node::Tabstop(2),
                text("c"),
                Node::Tabstop(0)
            ]
        );
        assert_eq!(parse("$12"), [Node::Tabstop(12)]);
    }

    #[test]
    fn placeholders_nest() {
        assert_eq!(
            parse("${1:a ${2:b} c}"),
            [Node::Placeholder(
                1,
                vec![
                    text("a "),
                    Node::Placeholder(2, vec![text("b")]),
                    text(" c")
                ]
            )]
        );
        assert_eq!(parse("${1:}"), [Node::Placeholder(1, Vec::new())]);
        assert_eq!(
            parse("${1:${2:${3:deep}}}"),
            [Node::Placeholder(
                1,
                vec![Node::Placeholder(
                    2,
                    vec![Node::Placeholder(3, vec![text("deep")])]
                )]
            )]
        );
    }

    #[test]
    fn choices_split_at_commas_and_honor_escapes() {
        assert_eq!(
            parse("${1|one,two,three|}"),
            [Node::Choice(
                1,
                vec!["one".into(), "two".into(), "three".into()]
            )]
        );
        assert_eq!(
            parse(r"${1|a\,b,c\|d,e\\f|}"),
            [Node::Choice(
                1,
                vec!["a,b".into(), "c|d".into(), r"e\f".into()]
            )]
        );
        assert_eq!(parse("${1||}"), [Node::Choice(1, vec![String::new()])]);
    }

    #[test]
    fn variables_have_defaults_and_transforms() {
        assert_eq!(parse("$TM_FILENAME"), [variable("TM_FILENAME")]);
        assert_eq!(
            parse("${TM_FILENAME}x"),
            [variable("TM_FILENAME"), text("x")]
        );
        assert_eq!(
            parse("${name:fallback $1}"),
            [Node::Variable {
                name: "name".into(),
                default: Some(vec![text("fallback "), Node::Tabstop(1)]),
                transform: None
            }]
        );
        assert_eq!(
            parse(r"${TM_FILENAME/(.*)\..+$/$1/g}"),
            [Node::Variable {
                name: "TM_FILENAME".into(),
                default: None,
                transform: Some(RawTransform {
                    regex: r"(.*)\..+$".into(),
                    format: "$1".into(),
                    options: "g".into()
                })
            }]
        );
        // An escaped slash is a slash for the regular expression.
        assert_eq!(
            parse(r"${X/a\/b/c/}"),
            [Node::Variable {
                name: "X".into(),
                default: None,
                transform: Some(RawTransform {
                    regex: "a/b".into(),
                    format: "c".into(),
                    options: String::new()
                })
            }]
        );
    }

    #[test]
    fn the_slashes_of_a_format_group_do_not_end_the_format() {
        assert_eq!(
            parse("${X/(.*)/${1:/upcase}-$1/g}"),
            [Node::Variable {
                name: "X".into(),
                default: None,
                transform: Some(RawTransform {
                    regex: "(.*)".into(),
                    format: "${1:/upcase}-$1".into(),
                    options: "g".into()
                })
            }]
        );
    }

    #[test]
    fn a_transform_of_a_mirror_is_a_mirror() {
        assert_eq!(parse("${1/a/b/}"), [Node::Tabstop(1)]);
    }

    #[test]
    fn escapes_make_text_of_syntax() {
        assert_eq!(parse(r"\$1 \} \\ \n"), [text(r"$1 } \ \n")]);
        // A closing brace is text outside of a placeholder.
        assert_eq!(parse("}"), [text("}")]);
        assert_eq!(
            parse(r"${1:a\}b}"),
            [Node::Placeholder(1, vec![text("a}b")])]
        );
    }

    #[test]
    fn malformed_input_is_text() {
        assert_eq!(parse("$"), [text("$")]);
        assert_eq!(parse("cost: $ 5"), [text("cost: $ 5")]);
        assert_eq!(parse("${"), [text("${")]);
        assert_eq!(parse("${1:abc"), [text("${1:abc")]);
        assert_eq!(parse("${1|a,b}"), [text("${1|a,b}")]);
        assert_eq!(parse("${1 }"), [text("${1 }")]);
        assert_eq!(parse("${:x}"), [text("${:x}")]);
        assert_eq!(parse("${1/a/b"), [text("${1/a/b")]);
        // Too big for a number.
        assert_eq!(parse("$99999999999"), [text("$99999999999")]);
        // What follows a failed form is still read.
        assert_eq!(parse("${oops $1"), [text("${oops "), Node::Tabstop(1)]);
    }

    #[test]
    fn nesting_has_a_limit() {
        let deep = "${1:".repeat(MAX_DEPTH + 8) + "x" + &"}".repeat(MAX_DEPTH + 8);
        // It does not overflow the stack, and the text is kept.
        let nodes = parse(&deep);
        assert!(matches!(nodes.first(), Some(Node::Placeholder(1, _))));
    }
}
