//! An XML formatter that leaves what is written alone wherever spaces can matter.
//!
//! Elements that hold elements, comments and instructions, and nothing else, get a line to
//! each and one more level of indentation; a blank line between two stays, and a comment
//! written on the line of the one before it stays there. Elements that hold text only stay on
//! their line, unless line breaks set the text apart. Elements that hold text between other
//! nodes, which is a paragraph, and those with `xml:space="preserve"` keep their content just
//! as it is. Attributes are not reordered and their values are not touched; a start tag that is
//! too wide for the line gets an attribute to a line, with its `>` or `/>` after the last one,
//! and a self-closing tag keeps the space it had before its slash.
//!
//! The result must parse again to the same names, attributes, text and comments.

mod parse;
mod print;

use parse::{Node, parse};

use crate::{Error, Options};

#[cfg(test)]
mod tests;

pub fn format(text: &str, options: &Options) -> Result<String, Error> {
    let nodes = parse(text)?;
    let formatted = print::print(text, &nodes, options);
    check(text, &nodes, &formatted)?;
    Ok(formatted)
}

/// Fails when `formatted` does not say what `text` said.
fn check(text: &str, nodes: &[Node], formatted: &str) -> Result<(), Error> {
    let again = parse(formatted)
        .map_err(|err| Error::Unsafe(format!("the result does not parse: {err}")))?;
    if signature(text, nodes) == signature(formatted, &again) {
        Ok(())
    } else {
        Err(Error::Unsafe("its content differs".to_owned()))
    }
}

/// What a document says: its tags and their attributes, its comments, instructions and
/// character data as they are, and its text with the whitespace around words not counted.
fn signature(text: &str, nodes: &[Node]) -> Vec<String> {
    let words = |part: &str| part.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut found = Vec::new();
    for node in nodes {
        match node {
            Node::Element(element) => {
                let mut start = format!("<{}", &text[element.name.clone()]);
                for attribute in &element.attributes {
                    start.push(' ');
                    start.push_str(&text[attribute.name.clone()]);
                    start.push('=');
                    start.push_str(&text[attribute.value.clone()]);
                }
                start.push_str(if element.self_closing { "/>" } else { ">" });
                found.push(start);
                found.extend(signature(text, &element.children));
                found.push(format!("</{}>", &text[element.name.clone()]));
            }
            Node::Text(range) => {
                let part = words(&text[range.clone()]);
                if !part.is_empty() {
                    found.push(part);
                }
            }
            Node::Comment(range) => found.push(words(&text[range.clone()])),
            Node::CData(range) | Node::Instruction(range) | Node::Doctype(range) => {
                found.push(text[range.clone()].to_owned());
            }
        }
    }
    found
}
