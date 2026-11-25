use std::ops::Range;

use super::MAX_DEPTH;
use super::lex::{Kind, Token};
use crate::Error;

/// The text of a file: a value between comments.
#[derive(Debug)]
pub struct Document {
    /// Comments above the value, or all the text when there is no value.
    pub before: Vec<Comment>,
    pub root: Option<Node>,
    /// Comments below the value.
    pub after: Vec<Comment>,
}

#[derive(Debug)]
pub enum Node {
    /// A string, number, `true`, `false` or `null`, as it is written.
    Scalar(Range<usize>),
    Array(List),
    Object(List),
}

/// The inside of an array or an object.
#[derive(Debug)]
pub struct List {
    pub entries: Vec<Entry>,
    /// Whether a line break follows the opening bracket.
    pub open_break: bool,
    /// Whether the text between the brackets has a line break.
    pub spread: bool,
    /// Whether a comma follows the last item.
    pub trailing_comma: bool,
}

#[derive(Debug)]
pub enum Entry {
    Item(Item),
    Comment(Comment),
}

#[derive(Debug)]
pub struct Item {
    /// Block comments written before it on its line.
    pub inline: Vec<Range<usize>>,
    /// The key, in an object.
    pub key: Option<Range<usize>>,
    pub value: Node,
    /// Whether a blank line comes before it.
    pub blank_before: bool,
}

#[derive(Debug)]
pub struct Comment {
    pub range: Range<usize>,
    /// Whether it sits at the end of the line of what came before it.
    pub trailing: bool,
    pub blank_before: bool,
}

pub fn parse(text: &str, tokens: &[Token]) -> Result<Document, Error> {
    let mut parser = Parser {
        text,
        tokens,
        at: 0,
        depth: 0,
    };
    parser.document()
}

struct Parser<'a> {
    text: &'a str,
    tokens: &'a [Token],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn describe(&self, token: &Token) -> String {
        let word = &self.text[token.start..token.end];
        if token.kind.is_comment() {
            "a comment".to_owned()
        } else if word.len() > 12 {
            format!("`{}…`", word.chars().take(12).collect::<String>())
        } else {
            format!("`{word}`")
        }
    }

    fn unexpected(&self, token: &Token, wanted: &str) -> Error {
        Error::syntax_at(
            self.text,
            token.start,
            format!("expected {wanted}, found {}", self.describe(token)),
        )
    }

    /// Whether `token`, the next one, is a block comment before an item on its line.
    fn is_inline(&self, token: &Token) -> bool {
        token.kind == Kind::BlockComment
            && token.newlines_before == 0
            && self.tokens.get(self.at + 1).is_some_and(|next| {
                next.newlines_before == 0
                    && matches!(next.kind, Kind::Str | Kind::Atom | Kind::Open)
            })
    }

    fn comment(&mut self, trailing: bool) -> Comment {
        let token = self.tokens[self.at];
        self.at += 1;
        Comment {
            range: token.start..token.end,
            trailing: trailing && token.newlines_before == 0,
            blank_before: token.newlines_before >= 2,
        }
    }

    fn document(&mut self) -> Result<Document, Error> {
        let mut before = Vec::new();
        while self.peek().is_some_and(|token| token.kind.is_comment()) {
            before.push(self.comment(false));
        }
        let mut document = Document {
            before,
            root: None,
            after: Vec::new(),
        };
        if self.peek().is_none() {
            return Ok(document);
        }
        document.root = Some(self.value()?);
        while let Some(token) = self.peek().copied() {
            if !token.kind.is_comment() {
                return Err(self.unexpected(&token, "the end of the file"));
            }
            document.after.push(self.comment(true));
        }
        Ok(document)
    }

    fn value(&mut self) -> Result<Node, Error> {
        let Some(token) = self.peek().copied() else {
            return Err(Error::syntax_at(
                self.text,
                self.text.len(),
                "a value is missing",
            ));
        };
        match token.kind {
            Kind::Str | Kind::Atom => {
                self.at += 1;
                Ok(Node::Scalar(token.start..token.end))
            }
            Kind::Open => self.list(token),
            _ => Err(self.unexpected(&token, "a value")),
        }
    }

    fn list(&mut self, open: Token) -> Result<Node, Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Error::TooDeep);
        }
        self.at += 1;
        let object = self.text.as_bytes()[open.start] == b'{';
        let mut list = List {
            entries: Vec::new(),
            open_break: self.peek().is_some_and(|token| token.newlines_before > 0),
            spread: false,
            trailing_comma: false,
        };
        let mut inline = Vec::new();
        let close = loop {
            let Some(token) = self.peek().copied() else {
                return Err(Error::syntax_at(
                    self.text,
                    open.start,
                    "this list is never closed",
                ));
            };
            match token.kind {
                Kind::LineComment | Kind::BlockComment => {
                    if self.is_inline(&token) {
                        self.at += 1;
                        inline.push(token.start..token.end);
                    } else {
                        list.entries.push(Entry::Comment(self.comment(true)));
                    }
                }
                Kind::Close => {
                    self.at += 1;
                    break token;
                }
                Kind::Str | Kind::Atom | Kind::Open => {
                    let item = self.item(object, std::mem::take(&mut inline), &mut list)?;
                    list.entries.push(Entry::Item(item));
                    self.after_item(&mut list)?;
                }
                _ => return Err(self.unexpected(&token, "a value or the end of the list")),
            }
        };
        let closes = self.text.as_bytes()[close.start] == if object { b'}' } else { b']' };
        if !closes {
            return Err(Error::syntax_at(
                self.text,
                close.start,
                format!(
                    "this does not close the list of line {}",
                    self.text[..open.start].matches('\n').count() + 1
                ),
            ));
        }
        for range in inline {
            list.entries.push(Entry::Comment(Comment {
                range,
                trailing: false,
                blank_before: false,
            }));
        }
        list.spread = self.text[open.start..close.end].contains('\n');
        self.depth -= 1;
        Ok(if object {
            Node::Object(list)
        } else {
            Node::Array(list)
        })
    }

    /// One item, with its key and the comments around it.
    fn item(
        &mut self,
        object: bool,
        inline: Vec<Range<usize>>,
        list: &mut List,
    ) -> Result<Item, Error> {
        let first = self.tokens[self.at];
        let key = if object {
            if first.kind != Kind::Str {
                return Err(self.unexpected(&first, "a key"));
            }
            self.at += 1;
            self.hoist_comments(list);
            match self.peek().copied() {
                Some(colon) if colon.kind == Kind::Colon => self.at += 1,
                Some(other) => return Err(self.unexpected(&other, "`:`")),
                None => {
                    return Err(Error::syntax_at(
                        self.text,
                        self.text.len(),
                        "`:` is missing",
                    ));
                }
            }
            self.hoist_comments(list);
            Some(first.start..first.end)
        } else {
            None
        };
        Ok(Item {
            inline,
            key,
            value: self.value()?,
            blank_before: first.newlines_before >= 2,
        })
    }

    /// Takes the comments between a key and its value out before the item: they cannot stay
    /// where they are written, and nothing is lost.
    fn hoist_comments(&mut self, list: &mut List) {
        while self.peek().is_some_and(|token| token.kind.is_comment()) {
            let mut comment = self.comment(false);
            comment.blank_before = false;
            list.entries.push(Entry::Comment(comment));
        }
    }

    /// What follows an item: comments, then a comma or the end of the list.
    fn after_item(&mut self, list: &mut List) -> Result<(), Error> {
        list.trailing_comma = false;
        let mut comma = false;
        loop {
            let Some(token) = self.peek().copied() else {
                return Ok(());
            };
            match token.kind {
                Kind::LineComment | Kind::BlockComment => {
                    if comma && self.is_inline(&token) {
                        list.trailing_comma = false;
                        return Ok(());
                    }
                    list.entries.push(Entry::Comment(self.comment(true)));
                }
                Kind::Comma if !comma => {
                    self.at += 1;
                    comma = true;
                    list.trailing_comma = true;
                }
                Kind::Comma => return Err(self.unexpected(&token, "a value")),
                Kind::Close => return Ok(()),
                Kind::Str | Kind::Atom | Kind::Open if comma => {
                    list.trailing_comma = false;
                    return Ok(());
                }
                _ => return Err(self.unexpected(&token, "`,` or the end of the list")),
            }
        }
    }
}

/// The value of `text`, which may have comments and trailing commas.
pub fn to_value(text: &str) -> Result<serde_json::Value, Error> {
    let tokens = super::lex::lex(text)?;
    let document = parse(text, &tokens)?;
    Ok(document
        .root
        .map_or(serde_json::Value::Null, |node| value_of(text, &node)))
}

fn value_of(text: &str, node: &Node) -> serde_json::Value {
    match node {
        Node::Scalar(range) => serde_json::from_str(&text[range.clone()]).unwrap_or_default(),
        Node::Array(list) => serde_json::Value::Array(
            items(list)
                .map(|item| value_of(text, &item.value))
                .collect(),
        ),
        Node::Object(list) => serde_json::Value::Object(
            items(list)
                .filter_map(|item| {
                    let key = serde_json::from_str::<String>(&text[item.key.clone()?]).ok()?;
                    Some((key, value_of(text, &item.value)))
                })
                .collect(),
        ),
    }
}

pub fn items(list: &List) -> impl Iterator<Item = &Item> {
    list.entries.iter().filter_map(|entry| match entry {
        Entry::Item(item) => Some(item),
        Entry::Comment(_) => None,
    })
}
