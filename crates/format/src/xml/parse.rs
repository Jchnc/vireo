//! Reads XML into a tree that keeps everything the printer needs to put it back: where each
//! piece sits in the text, and so what was written inside a piece that is kept as it is.

use std::ops::Range;

use crate::Error;

/// How deep elements may nest.
const MAX_DEPTH: usize = 500;

#[derive(Debug)]
pub enum Node {
    Element(Element),
    /// Text between tags; whitespace is text too.
    Text(Range<usize>),
    /// `<!-- … -->`, whole.
    Comment(Range<usize>),
    /// `<![CDATA[ … ]]>`, whole.
    CData(Range<usize>),
    /// `<? … ?>`, whole; the XML declaration is one.
    Instruction(Range<usize>),
    /// `<!DOCTYPE … >`, whole, with its internal subset.
    Doctype(Range<usize>),
}

#[derive(Debug)]
pub struct Element {
    pub name: Range<usize>,
    pub attributes: Vec<Attribute>,
    /// Written `<a/>`.
    pub self_closing: bool,
    /// Written `<a />`, with a space before the slash.
    pub space_before_slash: bool,
    /// The text between the start tag and the end tag.
    pub content: Range<usize>,
    pub children: Vec<Node>,
    /// Whether `xml:space="preserve"` is on it.
    pub preserve: bool,
}

#[derive(Debug)]
pub struct Attribute {
    pub name: Range<usize>,
    /// The value without its quotes.
    pub value: Range<usize>,
    pub quote: char,
}

/// An element that is not closed yet.
struct Open {
    element: Element,
    start: usize,
    children: Vec<Node>,
}

pub fn parse(text: &str) -> Result<Vec<Node>, Error> {
    let mut top = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if !rest.starts_with('<') {
            let end = rest.find('<').map_or(text.len(), |end| at + end);
            if stack.is_empty() && !text[at..end].trim().is_empty() {
                return Err(Error::syntax_at(
                    text,
                    at + (text[at..end].len() - text[at..end].trim_start().len()),
                    "text outside of an element",
                ));
            }
            push(&mut stack, &mut top, Node::Text(at..end));
            at = end;
            continue;
        }
        if rest.starts_with("<!--") {
            let end = find(text, at, 4, "-->", "this comment never ends")?;
            push(&mut stack, &mut top, Node::Comment(at..end));
            at = end;
        } else if rest.starts_with("<![CDATA[") {
            if stack.is_empty() {
                return Err(Error::syntax_at(text, at, "text outside of an element"));
            }
            let end = find(text, at, 9, "]]>", "this CDATA section never ends")?;
            push(&mut stack, &mut top, Node::CData(at..end));
            at = end;
        } else if rest.starts_with("<?") {
            let end = find(text, at, 2, "?>", "this instruction never ends")?;
            push(&mut stack, &mut top, Node::Instruction(at..end));
            at = end;
        } else if rest
            .as_bytes()
            .get(..9)
            .is_some_and(|head| head.eq_ignore_ascii_case(b"<!DOCTYPE"))
        {
            let end = doctype_end(text, at)?;
            push(&mut stack, &mut top, Node::Doctype(at..end));
            at = end;
        } else if rest.starts_with("</") {
            at = end_tag(text, at, &mut stack, &mut top)?;
        } else {
            let (mut element, end) = start_tag(text, at)?;
            if element.self_closing {
                element.content = end..end;
                push(&mut stack, &mut top, Node::Element(element));
            } else {
                if stack.len() >= MAX_DEPTH {
                    return Err(Error::TooDeep);
                }
                element.content = end..end;
                stack.push(Open {
                    element,
                    start: at,
                    children: Vec::new(),
                });
            }
            at = end;
        }
    }
    if let Some(open) = stack.last() {
        let name = &text[open.element.name.clone()];
        return Err(Error::syntax_at(
            text,
            open.start,
            format!("`<{name}>` is never closed"),
        ));
    }
    Ok(top)
}

/// Adds `node` to the element that is open, or to the top of the document.
fn push(stack: &mut [Open], top: &mut Vec<Node>, node: Node) {
    match stack.last_mut() {
        Some(open) => open.children.push(node),
        None => top.push(node),
    }
}

/// The end of the piece that starts at `at`, after `skip` bytes, and ends with `close`.
fn find(text: &str, at: usize, skip: usize, close: &str, message: &str) -> Result<usize, Error> {
    text[at + skip..]
        .find(close)
        .map(|end| at + skip + end + close.len())
        .ok_or_else(|| Error::syntax_at(text, at, message))
}

/// The end of the document type declaration at `at`, which may hold a subset in brackets with
/// declarations of its own.
fn doctype_end(text: &str, at: usize) -> Result<usize, Error> {
    let bytes = text.as_bytes();
    let (mut depth, mut quote) = (0_usize, None);
    for (offset, &byte) in bytes[at + 9..].iter().enumerate() {
        match (quote, byte) {
            (Some(open), _) if byte == open => quote = None,
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'[') => depth += 1,
            (None, b']') => depth = depth.saturating_sub(1),
            (None, b'>') if depth == 0 => return Ok(at + 9 + offset + 1),
            _ => {}
        }
    }
    Err(Error::syntax_at(text, at, "this declaration never ends"))
}

fn end_tag(
    text: &str,
    at: usize,
    stack: &mut Vec<Open>,
    top: &mut Vec<Node>,
) -> Result<usize, Error> {
    let Some(close) = text[at..].find('>') else {
        return Err(Error::syntax_at(text, at, "this end tag never ends"));
    };
    let end = at + close + 1;
    let name = text[at + 2..end - 1].trim_end();
    let Some(open) = stack.pop() else {
        return Err(Error::syntax_at(
            text,
            at,
            format!("`</{name}>` closes nothing"),
        ));
    };
    let expected = &text[open.element.name.clone()];
    if name != expected {
        return Err(Error::syntax_at(
            text,
            at,
            format!(
                "`</{name}>` does not close `<{expected}>` of line {}",
                text[..open.start].matches('\n').count() + 1
            ),
        ));
    }
    let mut element = open.element;
    element.content.end = at;
    element.children = open.children;
    push(stack, top, Node::Element(element));
    Ok(end)
}

/// The start tag at `at`, and where it ends.
fn start_tag(text: &str, at: usize) -> Result<(Element, usize), Error> {
    let bytes = text.as_bytes();
    let is_space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r');
    let never_ends = || Error::syntax_at(text, at, "this tag never ends");
    let skip_space = |mut from: usize| {
        while bytes.get(from).is_some_and(|&byte| is_space(byte)) {
            from += 1;
        }
        from
    };
    let name_start = at + 1;
    let mut cursor = name_start;
    while bytes
        .get(cursor)
        .is_some_and(|&byte| !is_space(byte) && byte != b'>' && byte != b'/')
    {
        cursor += 1;
    }
    let first = text[name_start..cursor].chars().next();
    if !first.is_some_and(|ch| ch.is_alphabetic() || ch == '_' || ch == ':') {
        return Err(Error::syntax_at(text, at, "`<` does not start a tag"));
    }
    let mut element = Element {
        name: name_start..cursor,
        attributes: Vec::new(),
        self_closing: false,
        space_before_slash: false,
        content: 0..0,
        children: Vec::new(),
        preserve: false,
    };
    loop {
        let after_space = skip_space(cursor);
        let spaced = after_space > cursor;
        cursor = after_space;
        match bytes.get(cursor) {
            None => return Err(never_ends()),
            Some(b'>') => return Ok((element, cursor + 1)),
            Some(b'/') => {
                if bytes.get(cursor + 1) != Some(&b'>') {
                    return Err(Error::syntax_at(text, cursor, "expected `>` after `/`"));
                }
                element.self_closing = true;
                element.space_before_slash = spaced;
                return Ok((element, cursor + 2));
            }
            Some(_) => {}
        }
        let attribute_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|&byte| !is_space(byte) && !matches!(byte, b'=' | b'>' | b'/'))
        {
            cursor += 1;
        }
        let name = attribute_start..cursor;
        if name.is_empty() {
            return Err(Error::syntax_at(text, cursor, "expected an attribute name"));
        }
        cursor = skip_space(cursor);
        if bytes.get(cursor) != Some(&b'=') {
            return Err(if cursor >= bytes.len() {
                never_ends()
            } else {
                Error::syntax_at(
                    text,
                    attribute_start,
                    format!("the attribute `{}` has no value", &text[name]),
                )
            });
        }
        cursor = skip_space(cursor + 1);
        let quote = match bytes.get(cursor) {
            Some(&byte @ (b'"' | b'\'')) => byte,
            None => return Err(never_ends()),
            Some(_) => {
                return Err(Error::syntax_at(
                    text,
                    cursor,
                    "an attribute value must be quoted",
                ));
            }
        };
        let value_start = cursor + 1;
        let Some(length) = text[value_start..].find(char::from(quote)) else {
            return Err(Error::syntax_at(text, cursor, "this value never ends"));
        };
        let value = value_start..value_start + length;
        cursor = value.end + 1;
        if &text[name.clone()] == "xml:space" && &text[value.clone()] == "preserve" {
            element.preserve = true;
        }
        element.attributes.push(Attribute {
            name,
            value,
            quote: char::from(quote),
        });
    }
}
