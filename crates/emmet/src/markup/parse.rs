//! Reading an abbreviation of markup into elements.
//!
//! ```text
//! sequence   ::= item (('>' | '+' | '^'+) item)*
//! item       ::= (element | '(' sequence ')') ('*' number?)?
//! element    ::= name? (('#' id) | ('.' class) | '[' attributes ']' | '{' text '}')*
//! ```
//!
//! `>` opens a child, `+` is a sibling and each `^` climbs one level up before the next
//! element. A `+` that ends the abbreviation asks for the child that suits the element.

use super::tree::{Attribute, Decoration, Element, Group, Node, Part, Repeat, Template, Value};
use crate::error::Error;

/// The most an element or a group is repeated.
pub(super) const MAX_REPEAT: usize = 500;

/// The most levels of nesting: how deep the elements of `>` go, and how deep the groups of `(`.
/// The rest of the work follows the tree down, one call for each of them.
const MAX_DEPTH: usize = 64;

/// Reads `source`.
pub(super) fn parse(source: &str) -> Result<Vec<Node>, Error> {
    if source.trim().is_empty() {
        return Err(Error::Empty);
    }
    let mut parser = Parser {
        chars: source.char_indices().collect(),
        at: 0,
        keys: 0,
        groups: 0,
    };
    let nodes = parser.sequence(false)?;
    match parser.peek() {
        None => Ok(nodes),
        Some(found) => Err(parser.unexpected(found)),
    }
}

struct Parser {
    chars: Vec<(usize, char)>,
    at: usize,
    keys: usize,
    /// How many groups are open.
    groups: usize,
}

/// Puts `node` among the children of the element that is open, or among the roots.
fn attach(open: &mut [Element], roots: &mut Vec<Node>, node: Node) {
    match open.last_mut() {
        Some(parent) => parent.children.push(node),
        None => roots.push(node),
    }
}

/// Closes the element that is open, which goes among the children of the one around it.
fn close(open: &mut Vec<Element>, roots: &mut Vec<Node>) {
    if let Some(element) = open.pop() {
        attach(open, roots, Node::Element(element));
    }
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).map(|(_, c)| *c)
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += 1;
        }
        found
    }

    fn unexpected(&self, found: char) -> Error {
        Error::Unexpected {
            at: self.chars.get(self.at).map_or(0, |(at, _)| *at),
            found,
        }
    }

    /// Whether what is read ends here: with the text, or, in a group, with its parenthesis.
    fn finished(&self, nested: bool) -> bool {
        match self.peek() {
            None => true,
            Some(')') => nested,
            Some(_) => false,
        }
    }

    fn sequence(&mut self, nested: bool) -> Result<Vec<Node>, Error> {
        let mut roots = Vec::new();
        let mut open: Vec<Element> = Vec::new();
        loop {
            let mut item = self.item()?;
            match self.peek() {
                Some('>') => {
                    self.at += 1;
                    let Node::Element(element) = item else {
                        return Err(self.unexpected('>'));
                    };
                    if self.finished(nested) {
                        return Err(Error::Incomplete);
                    }
                    if open.len() >= MAX_DEPTH {
                        return Err(Error::TooLarge);
                    }
                    open.push(element);
                }
                Some('+') => {
                    self.at += 1;
                    if self.finished(nested) {
                        match &mut item {
                            Node::Element(element) => element.implicit_child = true,
                            Node::Group(_) => return Err(Error::Incomplete),
                        }
                        attach(&mut open, &mut roots, item);
                        break;
                    }
                    attach(&mut open, &mut roots, item);
                }
                Some('^') => {
                    attach(&mut open, &mut roots, item);
                    while self.eat('^') {
                        close(&mut open, &mut roots);
                    }
                    // `a>b^+c` and `a>b^c` are the same.
                    self.eat('+');
                    if self.finished(nested) {
                        return Err(Error::Incomplete);
                    }
                }
                _ => {
                    attach(&mut open, &mut roots, item);
                    break;
                }
            }
        }
        while !open.is_empty() {
            close(&mut open, &mut roots);
        }
        Ok(roots)
    }

    fn item(&mut self) -> Result<Node, Error> {
        if self.eat('(') {
            if self.groups >= MAX_DEPTH {
                return Err(Error::TooLarge);
            }
            self.groups += 1;
            let children = self.sequence(true)?;
            self.groups -= 1;
            if !self.eat(')') {
                return Err(Error::Unclosed('('));
            }
            let repeat = self.repeat()?;
            return Ok(Node::Group(Group { children, repeat }));
        }
        self.element().map(Node::Element)
    }

    fn element(&mut self) -> Result<Element, Error> {
        let key = self.keys;
        self.keys += 1;
        let first = self.at;
        let name = self.name(is_name_char);
        if let Some(Part::Text(text)) = name.0.first()
            && !text.starts_with(char::is_alphabetic)
        {
            return Err(Error::Unexpected {
                at: self.chars.get(first).map_or(0, |(at, _)| *at),
                found: text.chars().next().unwrap_or_default(),
            });
        }
        let mut decorations = Vec::new();
        let mut text = None;
        loop {
            match self.peek() {
                Some('#') => {
                    self.at += 1;
                    decorations.push(Decoration::Id(self.required(is_class_char)?));
                }
                Some('.') => {
                    self.at += 1;
                    decorations.push(Decoration::Class(self.required(is_class_char)?));
                }
                Some('[') => {
                    self.at += 1;
                    self.attributes(&mut decorations)?;
                }
                Some('{') if text.is_none() => {
                    self.at += 1;
                    text = Some(self.text()?);
                }
                _ => break,
            }
        }
        let repeat = self.repeat()?;
        if self.at == first {
            return match self.peek() {
                Some(found) => Err(self.unexpected(found)),
                None => Err(Error::Incomplete),
            };
        }
        Ok(Element {
            key,
            name: (!name.is_empty()).then_some(name),
            decorations,
            text,
            children: Vec::new(),
            repeat,
            implicit_child: false,
        })
    }

    /// A name: letters and digits, hyphens and colons, and the `$` that count.
    fn name(&mut self, accepts: fn(char) -> bool) -> Template {
        let mut parts = Vec::new();
        let mut text = String::new();
        while let Some(c) = self.peek() {
            if c == '$' {
                flush(&mut text, &mut parts);
                self.at += 1;
                parts.push(self.count());
            } else if accepts(c) {
                text.push(c);
                self.at += 1;
            } else {
                break;
            }
        }
        flush(&mut text, &mut parts);
        Template(parts)
    }

    /// A name that has to be there, such as the one after a `#`.
    fn required(&mut self, accepts: fn(char) -> bool) -> Result<Template, Error> {
        let name = self.name(accepts);
        if name.is_empty() {
            return match self.peek() {
                Some(found) => Err(self.unexpected(found)),
                None => Err(Error::Incomplete),
            };
        }
        Ok(name)
    }

    /// The run of `$` after its first, with the `@` that says how it counts.
    fn count(&mut self) -> Part {
        let mut width = 1;
        while self.eat('$') {
            width += 1;
        }
        let mut reverse = false;
        let mut base = 1;
        if self.peek() == Some('@') {
            self.at += 1;
            reverse = self.eat('-');
            if let Some(number) = self.number() {
                base = number;
            }
        }
        Part::Count {
            width,
            reverse,
            base,
        }
    }

    fn number(&mut self) -> Option<usize> {
        let from = self.at;
        let mut value = 0_usize;
        while let Some(digit) = self.peek().and_then(|c| c.to_digit(10)) {
            value = value.saturating_mul(10).saturating_add(digit as usize);
            self.at += 1;
        }
        (self.at > from).then_some(value)
    }

    fn repeat(&mut self) -> Result<Option<Repeat>, Error> {
        if !self.eat('*') {
            return Ok(None);
        }
        match self.number() {
            Some(0) => Err(Error::Repeat),
            Some(times) if times > MAX_REPEAT => Err(Error::TooLarge),
            Some(times) => Ok(Some(Repeat::Times(times))),
            None => Ok(Some(Repeat::PerLine)),
        }
    }

    /// The text of a `{...}`, after its brace.
    fn text(&mut self) -> Result<Template, Error> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut depth = 0_usize;
        loop {
            let Some(c) = self.peek() else {
                return Err(Error::Unclosed('{'));
            };
            self.at += 1;
            match c {
                '}' if depth == 0 => break,
                '}' => {
                    depth -= 1;
                    text.push(c);
                }
                '{' => {
                    depth += 1;
                    text.push(c);
                }
                '\\' => match self.peek() {
                    Some(escaped) => {
                        self.at += 1;
                        text.push(escaped);
                    }
                    None => return Err(Error::Unclosed('{')),
                },
                '$' => {
                    flush(&mut text, &mut parts);
                    parts.push(self.dollar());
                }
                other => text.push(other),
            }
        }
        flush(&mut text, &mut parts);
        Ok(Template(parts))
    }

    /// What a `$` is in a text or a value, which also has `$#`.
    fn dollar(&mut self) -> Part {
        if self.eat('#') {
            Part::Content
        } else {
            self.count()
        }
    }

    /// The attributes of a `[...]`, after its bracket.
    fn attributes(&mut self, into: &mut Vec<Decoration>) -> Result<(), Error> {
        loop {
            while self.peek().is_some_and(|c| c.is_whitespace() || c == ',') {
                self.at += 1;
            }
            match self.peek() {
                None => return Err(Error::Unclosed('[')),
                Some(']') => {
                    self.at += 1;
                    return Ok(());
                }
                Some(_) => {}
            }
            let name = self.attribute_name()?;
            let value = if self.eat('=') {
                self.value()?
            } else {
                Value::Empty
            };
            into.push(Decoration::Attribute(Attribute { name, value }));
        }
    }

    fn attribute_name(&mut self) -> Result<Template, Error> {
        let name = self.name(|c| !c.is_whitespace() && !matches!(c, '=' | ']' | '['));
        if name.is_empty() {
            return match self.peek() {
                Some(found) => Err(self.unexpected(found)),
                None => Err(Error::Unclosed('[')),
            };
        }
        Ok(name)
    }

    /// The value of an attribute: in quotes, in braces or as far as the next space.
    fn value(&mut self) -> Result<Value, Error> {
        let mut parts = Vec::new();
        let mut text = String::new();
        match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                self.at += 1;
                loop {
                    let Some(c) = self.peek() else {
                        return Err(Error::Unclosed(quote));
                    };
                    self.at += 1;
                    match c {
                        c if c == quote => break,
                        '\\' => {
                            if let Some(escaped) = self.peek() {
                                self.at += 1;
                                text.push(escaped);
                            }
                        }
                        '$' => {
                            flush(&mut text, &mut parts);
                            parts.push(self.dollar());
                        }
                        other => text.push(other),
                    }
                }
                flush(&mut text, &mut parts);
                Ok(Value::Text(Template(parts)))
            }
            Some('{') => {
                let mut depth = 0_usize;
                loop {
                    let Some(c) = self.peek() else {
                        return Err(Error::Unclosed('{'));
                    };
                    self.at += 1;
                    match c {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        '$' => {
                            flush(&mut text, &mut parts);
                            parts.push(self.dollar());
                            continue;
                        }
                        _ => {}
                    }
                    text.push(c);
                    if depth == 0 {
                        break;
                    }
                }
                flush(&mut text, &mut parts);
                Ok(Value::Expression(Template(parts)))
            }
            _ => {
                while let Some(c) = self.peek() {
                    if c.is_whitespace() || c == ']' {
                        break;
                    }
                    self.at += 1;
                    if c == '$' {
                        flush(&mut text, &mut parts);
                        parts.push(self.dollar());
                    } else {
                        text.push(c);
                    }
                }
                flush(&mut text, &mut parts);
                Ok(Value::Text(Template(parts)))
            }
        }
    }
}

fn flush(text: &mut String, parts: &mut Vec<Part>) {
    if !text.is_empty() {
        parts.push(Part::Text(std::mem::take(text)));
    }
}

/// The characters of the name of an element. A name starts with a letter or a `$`.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | ':')
}

/// The characters of an id and of a class.
fn is_class_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn literal(template: Option<&Template>) -> Option<String> {
        template.and_then(Template::literal)
    }

    fn elements(source: &str) -> Vec<Element> {
        parse(source)
            .unwrap()
            .into_iter()
            .map(|node| match node {
                Node::Element(element) => element,
                Node::Group(_) => panic!("a group"),
            })
            .collect()
    }

    #[test]
    fn a_name_with_an_id_and_classes() {
        let [element] = &elements("div#main.a.b")[..] else {
            panic!("one element")
        };
        assert_eq!(literal(element.name.as_ref()).as_deref(), Some("div"));
        assert_eq!(element.decorations.len(), 3);
        assert!(matches!(element.decorations[0], Decoration::Id(_)));
    }

    #[test]
    fn child_and_sibling_make_a_tree() {
        let roots = elements("ul>li+li");
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].children.len(), 2);
    }

    #[test]
    fn climbing_goes_up_one_level_for_each_caret() {
        let roots = elements("a>b>c^d^^e");
        assert_eq!(roots.len(), 2);
        assert_eq!(roots[0].children.len(), 2);
        let roots = elements("a>b>c^^d");
        assert_eq!(roots.len(), 2);
    }

    #[test]
    fn a_group_repeats_and_holds_siblings() {
        let nodes = parse("(a+b)*3+c").unwrap();
        let Node::Group(group) = &nodes[0] else {
            panic!("a group")
        };
        assert_eq!(group.children.len(), 2);
        assert_eq!(group.repeat, Some(Repeat::Times(3)));
        assert_eq!(nodes.len(), 2);
    }

    #[test]
    fn the_text_of_an_element_keeps_its_spaces_and_escapes() {
        let [element] = &elements("a{Click \\} here}")[..] else {
            panic!("one element")
        };
        assert_eq!(
            literal(element.text.as_ref()).as_deref(),
            Some("Click } here")
        );
    }

    #[test]
    fn attributes_may_be_quoted_braced_or_bare() {
        let [element] = &elements("a[href=x title=\"a b\" data-x c={y}]")[..] else {
            panic!("one element")
        };
        let attributes: Vec<_> = element
            .decorations
            .iter()
            .map(|decoration| match decoration {
                Decoration::Attribute(attribute) => attribute,
                _ => panic!("an attribute"),
            })
            .collect();
        assert_eq!(attributes.len(), 4);
        assert_eq!(attributes[2].value, Value::Empty);
        assert!(matches!(attributes[3].value, Value::Expression(_)));
        let Value::Text(title) = &attributes[1].value else {
            panic!("text")
        };
        assert_eq!(title.literal().as_deref(), Some("a b"));
    }

    #[test]
    fn dollars_count_with_their_width_and_direction() {
        let [element] = &elements("li.item$$@-3")[..] else {
            panic!("one element")
        };
        let Decoration::Class(class) = &element.decorations[0] else {
            panic!("a class")
        };
        assert_eq!(
            class.0[1],
            Part::Count {
                width: 2,
                reverse: true,
                base: 3
            }
        );
    }

    #[test]
    fn a_plus_at_the_end_asks_for_the_child_that_suits() {
        let [element] = &elements("ul+")[..] else {
            panic!("one element")
        };
        assert!(element.implicit_child);
    }

    #[test]
    fn what_is_not_an_abbreviation_is_an_error() {
        assert_eq!(parse(""), Err(Error::Empty));
        assert_eq!(parse("ul>"), Err(Error::Incomplete));
        assert_eq!(parse("div."), Err(Error::Incomplete));
        assert_eq!(parse("a[href"), Err(Error::Unclosed('[')));
        assert_eq!(parse("a{text"), Err(Error::Unclosed('{')));
        assert_eq!(parse("(a>b"), Err(Error::Unclosed('(')));
        assert_eq!(parse("a*0"), Err(Error::Repeat));
        assert_eq!(parse("a*9999"), Err(Error::TooLarge));
        assert!(matches!(parse("a)"), Err(Error::Unexpected { at: 1, .. })));
        assert!(matches!(parse(">a"), Err(Error::Unexpected { at: 0, .. })));
        assert!(matches!(parse("(a)>b"), Err(Error::Unexpected { .. })));
    }
}
