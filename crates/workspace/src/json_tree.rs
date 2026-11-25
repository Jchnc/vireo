//! Where the parts of a JSON file are written.
//!
//! The files Vireo reads are checked by `serde`, which tells what is wrong
//! with a value but not where it is written. The tree lists the objects, lists
//! and values of a text with their byte ranges, so that a mistake in an entry
//! can be pointed at in the text, and shown there as a squiggle.
//!
//! The text must be valid JSON without comments: see
//! [`crate::jsonc::lenient_json`], which keeps every offset where it was.

use std::ops::Range;

/// What a part of the text is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The members of an object, in the order they are written.
    Object(Vec<Field>),
    /// The elements of a list.
    Array(Vec<Node>),
    /// A string, number, `true`, `false` or `null`.
    Scalar,
}

/// One `"name": value` of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// The name, unescaped.
    pub name: String,
    /// Byte range of the name, quotes included.
    pub key: Range<usize>,
    pub value: Node,
}

/// A value with the place it is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Node {
    /// Byte range of the value.
    pub span: Range<usize>,
    pub kind: Kind,
}

impl Node {
    /// The members of the value, when it is an object.
    pub fn fields(&self) -> &[Field] {
        match &self.kind {
            Kind::Object(fields) => fields,
            _ => &[],
        }
    }

    /// The elements of the value, when it is a list.
    pub fn items(&self) -> &[Node] {
        match &self.kind {
            Kind::Array(items) => items,
            _ => &[],
        }
    }

    /// The member called `name`, when the value is an object that has one;
    /// the last, when it has several.
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields().iter().rev().find(|field| field.name == name)
    }

    /// Where a mistake about the member `name` is pointed at: its value, or
    /// [`Node::anchor`] when the object has no such member.
    pub fn place(&self, name: &str) -> Range<usize> {
        self.place_of(&[name])
    }

    /// Like [`Node::place`] for a member that may be written under any of
    /// several `names`; the first the object has.
    pub fn place_of(&self, names: &[&str]) -> Range<usize> {
        names
            .iter()
            .find_map(|name| self.field(name))
            .map_or_else(|| self.anchor(), |field| field.value.span.clone())
    }

    /// Where a mistake about the whole value is pointed at: the first
    /// character of an object or a list rather than all of its lines, or the
    /// value of a `name` an object has, which says which one it is.
    pub fn anchor(&self) -> Range<usize> {
        match (&self.kind, self.field("name")) {
            (Kind::Object(_), Some(name)) if name.value.kind == Kind::Scalar => {
                name.value.span.clone()
            }
            (Kind::Scalar, _) => self.span.clone(),
            _ => self.span.start..(self.span.start + 1).min(self.span.end),
        }
    }

    /// The smallest member name or value that holds `offset`, or the whole
    /// value when none does.
    pub fn innermost(&self, offset: usize) -> Range<usize> {
        let inside = |range: &Range<usize>| range.start <= offset && offset < range.end;
        match &self.kind {
            Kind::Object(fields) => fields
                .iter()
                .find_map(|field| {
                    if inside(&field.key) {
                        Some(field.key.clone())
                    } else if inside(&field.value.span) {
                        Some(field.value.innermost(offset))
                    } else {
                        None
                    }
                })
                .unwrap_or_else(|| self.span.clone()),
            Kind::Array(items) => items
                .iter()
                .find(|item| inside(&item.span))
                .map_or_else(|| self.span.clone(), |item| item.innermost(offset)),
            Kind::Scalar => self.span.clone(),
        }
    }
}

/// Walks the text.
struct Reader<'a> {
    text: &'a str,
    at: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_whitespace()) {
            self.at += 1;
        }
    }

    /// The range of the string that starts at the cursor.
    fn string(&mut self) -> Range<usize> {
        let start = self.at;
        self.at += 1;
        while let Some(byte) = self.peek() {
            self.at += 1;
            match byte {
                b'\\' => self.at += 1,
                b'"' => break,
                _ => {}
            }
        }
        start..self.at.min(self.text.len())
    }

    fn value(&mut self) -> Node {
        self.skip_space();
        let start = self.at;
        let kind = match self.peek() {
            Some(b'{') => Kind::Object(self.object()),
            Some(b'[') => Kind::Array(self.array()),
            Some(b'"') => {
                self.string();
                Kind::Scalar
            }
            _ => {
                while self
                    .peek()
                    .is_some_and(|byte| !b",}] \t\r\n".contains(&byte))
                {
                    self.at += 1;
                }
                Kind::Scalar
            }
        };
        Node {
            span: start..self.at.min(self.text.len()),
            kind,
        }
    }

    fn array(&mut self) -> Vec<Node> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => break,
                Some(b']') => {
                    self.at += 1;
                    break;
                }
                Some(b',') => self.at += 1,
                Some(_) => items.push(self.value()),
            }
        }
        items
    }

    fn object(&mut self) -> Vec<Field> {
        self.at += 1;
        let mut fields = Vec::new();
        loop {
            self.skip_space();
            match self.peek() {
                None => break,
                Some(b'}') => {
                    self.at += 1;
                    break;
                }
                Some(b',') => {
                    self.at += 1;
                    continue;
                }
                Some(_) => {}
            }
            let key = self.string();
            let name = serde_json::from_str(&self.text[key.clone()]).unwrap_or_default();
            self.skip_space();
            // The colon.
            self.at += 1;
            let value = self.value();
            fields.push(Field { name, key, value });
        }
        fields
    }
}

/// Lists the parts of `text`, which must be valid JSON without comments.
pub(crate) fn parse(text: &str) -> Node {
    Reader { text, at: 0 }.value()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_lists_and_values_know_their_places() {
        let text = r#"{ "a": [1, { "b": "x" }], "c": null }"#;
        let root = parse(text);
        assert_eq!(root.span, 0..text.len());
        let a = root.field("a").expect("a");
        assert_eq!(&text[a.key.clone()], "\"a\"");
        assert_eq!(&text[a.value.span.clone()], "[1, { \"b\": \"x\" }]");
        assert_eq!(a.value.items().len(), 2);
        let b = a.value.items()[1].field("b").expect("b");
        assert_eq!(&text[b.value.span.clone()], "\"x\"");
        assert_eq!(&text[root.place("c")], "null");
        assert!(root.field("nope").is_none());
    }

    #[test]
    fn strings_with_brackets_and_escapes_do_not_end_early() {
        let text = r#"{ "a\"b": "}]\\", "c": 1 }"#;
        let root = parse(text);
        assert_eq!(root.fields().len(), 2);
        assert_eq!(root.fields()[0].name, "a\"b");
        assert_eq!(&text[root.place("c")], "1");
    }

    #[test]
    fn the_last_member_of_a_name_is_the_one_asked_for() {
        let text = r#"{ "a": 1, "a": 2 }"#;
        assert_eq!(&text[parse(text).place("a")], "2");
    }

    #[test]
    fn a_mistake_about_a_whole_object_points_at_its_name_or_its_brace() {
        let text = r#"[ { "name": "Serve", "x": 1 }, { "x": 2 } ]"#;
        let root = parse(text);
        assert_eq!(&text[root.items()[0].anchor()], "\"Serve\"");
        assert_eq!(&text[root.items()[1].anchor()], "{");
        assert_eq!(&text[root.items()[1].place("missing")], "{");
    }

    #[test]
    fn the_innermost_part_holding_an_offset_is_found() {
        let text = r#"[{ "name": "a", "args": ["x", 5] }]"#;
        let root = parse(text);
        let at = |needle: &str| text.find(needle).expect("in text");
        assert_eq!(&text[root.innermost(at("5"))], "5");
        assert_eq!(&text[root.innermost(at("\"x\""))], "\"x\"");
        assert_eq!(&text[root.innermost(at("\"args\""))], "\"args\"");
        // Between members, the object that holds them.
        assert_eq!(
            &text[root.items()[0].innermost(at(", \"args\""))],
            &text[1..34]
        );
    }

    #[test]
    fn text_cut_short_does_not_panic() {
        for text in [
            "",
            "{",
            "{ \"a\"",
            "{ \"a\":",
            "[1,",
            "[{ \"a\": [",
            "\"abc",
        ] {
            let _ = parse(text);
        }
    }
}
