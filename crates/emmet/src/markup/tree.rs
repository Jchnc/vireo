//! What an abbreviation of markup is read into, and what it is resolved to.

/// A piece of the text of a name, a value or the text of an element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// Text as it is written.
    Text(String),
    /// A run of `$`: the number of the repeat the element is in, padded with zeros to `width`.
    /// `reverse` counts down, and `base` is where the count starts.
    Count {
        width: usize,
        reverse: bool,
        base: usize,
    },
    /// `$#`: the text that is wrapped.
    Content,
}

/// Text with the places in it that are filled in when the abbreviation is expanded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Template(pub Vec<Part>);

impl Template {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The text, when there is nothing in it to fill in.
    #[cfg(test)]
    pub fn literal(&self) -> Option<String> {
        let mut text = String::new();
        for part in &self.0 {
            match part {
                Part::Text(piece) => text.push_str(piece),
                _ => return None,
            }
        }
        Some(text)
    }
}

/// How often something is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Repeat {
    /// `*3`
    Times(usize),
    /// `*` alone: once for each line of the text that is wrapped.
    PerLine,
}

/// What an attribute is set to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    /// `[name]`: a place to type the value in.
    Empty,
    /// `[name=value]` or `[name="a value"]`.
    Text(Template),
    /// `[name={expression}]`, which a component takes.
    Expression(Template),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Attribute {
    pub name: Template,
    pub value: Value,
}

/// What follows the name of an element, in the order it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Decoration {
    Id(Template),
    Class(Template),
    Attribute(Attribute),
}

/// An element, or a text that stands alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Element {
    /// Tells it apart from the others, to find the one that wrapped text goes in.
    pub key: usize,
    pub name: Option<Template>,
    pub decorations: Vec<Decoration>,
    pub text: Option<Template>,
    pub children: Vec<Node>,
    pub repeat: Option<Repeat>,
    /// `ul+`: the element has the child that suits it.
    pub implicit_child: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Group {
    pub children: Vec<Node>,
    pub repeat: Option<Repeat>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    Element(Element),
    Group(Group),
}

// ---- resolved ----

/// What an attribute of a tag is set to, once resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Setting {
    /// A place to type, in quotes.
    Empty,
    /// A boolean attribute, which is written without a value.
    Bare,
    Text(String),
    Expression(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Attr {
    pub name: String,
    pub setting: Setting,
}

/// An element with everything filled in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Tag {
    pub name: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Item>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Tag(Tag),
    /// Text, which has several lines when it was wrapped.
    Text(String),
}
