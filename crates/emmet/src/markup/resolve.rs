//! Filling an abbreviation in: counting the `$`, naming the elements that are not named,
//! putting the names that stand for more in place, and placing the text that is wrapped.

use std::fmt::Write as _;

use super::lorem;
use super::parse::parse;
use super::snippets;
use super::tags::{implicit_child, implicit_name, is_boolean};
use super::tree::{
    Attr, Attribute, Decoration, Element, Item, Node, Part, Repeat, Setting, Tag, Template, Value,
};
use crate::Syntax;
use crate::error::Error;

/// The most elements and texts that an expansion may have.
const MAX_ITEMS: usize = 3000;
/// The deepest that names lead on to others.
const MAX_DEPTH: usize = 6;
/// The most words that `lorem` writes.
const MAX_WORDS: usize = 1000;

/// A repeat that is being written.
struct Counter {
    index: usize,
    count: usize,
    /// Whether each time takes one line of the wrapped text.
    per_line: bool,
}

pub(super) struct Resolver<'a> {
    syntax: Syntax,
    /// The lines of the text that is wrapped, without the indentation they share.
    wrapped: Option<&'a [String]>,
    /// The element the wrapped text goes in, when the abbreviation does not say where.
    target: Option<usize>,
    /// Whether the abbreviation says where the text that is wrapped goes, with `$#`.
    marked: bool,
    /// Whether the text that is wrapped has a place.
    placed: bool,
    counters: Vec<Counter>,
    /// The names that are being put in place, so that none is looked up inside itself.
    names: Vec<String>,
    /// How many texts of `lorem` have been written.
    lorem: u32,
    items: usize,
}

/// The element that is last in the deepest chain, which wrapped text is put in.
fn target(nodes: &[Node]) -> Option<usize> {
    match nodes.last()? {
        Node::Group(group) => target(&group.children),
        Node::Element(element) if element.children.is_empty() => Some(element.key),
        Node::Element(element) => target(&element.children),
    }
}

/// Whether `nodes` have a `$#` in them, which says where the wrapped text goes.
fn marks(nodes: &[Node]) -> bool {
    let marked = |template: &Template| template.0.contains(&Part::Content);
    nodes.iter().any(|node| match node {
        Node::Group(group) => marks(&group.children),
        Node::Element(element) => {
            element.name.as_ref().is_some_and(marked)
                || element.text.as_ref().is_some_and(marked)
                || element
                    .decorations
                    .iter()
                    .any(|decoration| match decoration {
                        Decoration::Id(template) | Decoration::Class(template) => marked(template),
                        Decoration::Attribute(attribute) => {
                            marked(&attribute.name)
                                || match &attribute.value {
                                    Value::Empty => false,
                                    Value::Text(value) | Value::Expression(value) => marked(value),
                                }
                        }
                    })
                || marks(&element.children)
        }
    })
}

impl<'a> Resolver<'a> {
    pub fn new(syntax: Syntax, wrapped: Option<&'a [String]>) -> Self {
        Self {
            syntax,
            wrapped,
            target: None,
            marked: false,
            placed: false,
            counters: Vec::new(),
            names: Vec::new(),
            lorem: 0,
            items: 0,
        }
    }

    /// The elements and the texts that `nodes` write.
    pub fn resolve(mut self, nodes: &[Node]) -> Result<Vec<Item>, Error> {
        self.target = target(nodes);
        self.marked = marks(nodes);
        let mut items = Vec::new();
        self.nodes(nodes, None, &mut items)?;
        if let Some(lines) = self.wrapped
            && !self.placed
        {
            items.push(Item::Text(lines.join("\n")));
        }
        Ok(items)
    }

    fn nodes(
        &mut self,
        nodes: &[Node],
        parent: Option<&str>,
        into: &mut Vec<Item>,
    ) -> Result<(), Error> {
        for node in nodes {
            let repeat = match node {
                Node::Group(group) => group.repeat,
                Node::Element(element) => element.repeat,
            };
            let times = match repeat {
                None => 1,
                Some(Repeat::Times(times)) => times,
                Some(Repeat::PerLine) => self.wrapped.map_or(1, |lines| lines.len().max(1)),
            };
            for index in 0..times {
                if repeat.is_some() {
                    self.counters.push(Counter {
                        index,
                        count: times,
                        per_line: repeat == Some(Repeat::PerLine) && self.wrapped.is_some(),
                    });
                }
                let done = match node {
                    Node::Group(group) => self.nodes(&group.children, parent, into),
                    Node::Element(element) => self.element(element, parent, into),
                };
                if repeat.is_some() {
                    self.counters.pop();
                }
                done?;
            }
        }
        Ok(())
    }

    fn count_item(&mut self) -> Result<(), Error> {
        self.items += 1;
        if self.items > MAX_ITEMS {
            return Err(Error::TooLarge);
        }
        Ok(())
    }

    fn element(
        &mut self,
        element: &Element,
        parent: Option<&str>,
        into: &mut Vec<Item>,
    ) -> Result<(), Error> {
        self.count_item()?;
        let name = element.name.as_ref().map(|name| self.fill(name));
        let text = element.text.as_ref().map(|text| self.fill(text));
        if element.decorations.is_empty() {
            match (&name, &text) {
                (None, Some(text)) => {
                    into.push(Item::Text(text.clone()));
                    return Ok(());
                }
                (Some(name), None) => {
                    if let Some(words) = lorem_words(name) {
                        self.lorem += 1;
                        into.push(Item::Text(lorem::text(
                            words.min(MAX_WORDS),
                            self.lorem - 1,
                        )));
                        return Ok(());
                    }
                }
                _ => {}
            }
        }
        let name = name.unwrap_or_else(|| implicit_name(parent).to_owned());
        let mut tag = self.base(&name, 0)?;
        self.decorate(&mut tag, &element.decorations);
        if let Some(text) = text {
            tag.children.push(Item::Text(text));
        }
        let mut children = Vec::new();
        self.nodes(&element.children, Some(&tag.name), &mut children)?;
        if element.implicit_child
            && let Some(child) = implicit_child(&tag.name)
            && let Ok(nodes) = parse(child)
        {
            self.nodes(&nodes, Some(&tag.name), &mut children)?;
        }
        if self.target == Some(element.key) && !self.marked && self.wrapped.is_some() {
            self.placed = true;
            children.push(Item::Text(self.content()));
        }
        tag.children.append(&mut children);
        into.push(Item::Tag(tag));
        Ok(())
    }

    /// The tag that `name` is: what it stands for when it stands for more, or a bare one.
    fn base(&mut self, name: &str, depth: usize) -> Result<Tag, Error> {
        let known = (self.syntax != Syntax::Xml
            && depth < MAX_DEPTH
            && !self.names.iter().any(|open| open == name))
        .then(|| snippets::lookup(name))
        .flatten();
        if let Some(abbreviation) = known
            && let Ok(nodes) = parse(abbreviation)
        {
            self.names.push(name.to_owned());
            let mut items = Vec::new();
            let counters = std::mem::take(&mut self.counters);
            let done = self.nodes(&nodes, None, &mut items);
            self.counters = counters;
            self.names.pop();
            done?;
            if let Some(Item::Tag(tag)) = items.into_iter().next() {
                return Ok(tag);
            }
        }
        Ok(Tag {
            name: name.to_owned(),
            attrs: Vec::new(),
            children: Vec::new(),
        })
    }

    /// Sets what follows the name on `tag`: later settings of an attribute replace earlier ones,
    /// and classes add up.
    fn decorate(&mut self, tag: &mut Tag, decorations: &[Decoration]) {
        for decoration in decorations {
            match decoration {
                Decoration::Id(id) => {
                    let id = self.fill(id);
                    set(&mut tag.attrs, "id", Setting::Text(id));
                }
                Decoration::Class(class) => {
                    let class = self.fill(class);
                    self.add_class(&mut tag.attrs, &class);
                }
                Decoration::Attribute(attribute) => {
                    let (name, setting) = self.attribute(attribute);
                    set(&mut tag.attrs, &name, setting);
                }
            }
        }
    }

    /// The name of the attribute that holds the classes.
    fn class_attribute(&self) -> &'static str {
        if self.syntax == Syntax::Jsx {
            "className"
        } else {
            "class"
        }
    }

    fn add_class(&self, attrs: &mut Vec<Attr>, class: &str) {
        let name = self.class_attribute();
        match attrs.iter_mut().find(|attr| attr.name == name) {
            Some(Attr {
                setting: Setting::Text(classes),
                ..
            }) => {
                classes.push(' ');
                classes.push_str(class);
            }
            Some(attr) => attr.setting = Setting::Text(class.to_owned()),
            None => attrs.push(Attr {
                name: name.to_owned(),
                setting: Setting::Text(class.to_owned()),
            }),
        }
    }

    fn attribute(&mut self, attribute: &Attribute) -> (String, Setting) {
        let mut name = self.fill(&attribute.name);
        if self.syntax == Syntax::Jsx {
            name = match name.as_str() {
                "class" => "className".to_owned(),
                "for" => "htmlFor".to_owned(),
                _ => name,
            };
        }
        let setting = match &attribute.value {
            Value::Empty if self.syntax != Syntax::Xml && is_boolean(&name) => Setting::Bare,
            Value::Empty => Setting::Empty,
            Value::Text(value) => Setting::Text(self.fill(value)),
            Value::Expression(value) => Setting::Expression(self.fill(value)),
        };
        (name, setting)
    }

    /// The text of a template, with its counts and the wrapped text in place.
    fn fill(&mut self, template: &Template) -> String {
        let mut text = String::new();
        for part in &template.0 {
            match part {
                Part::Text(piece) => text.push_str(piece),
                Part::Count {
                    width,
                    reverse,
                    base,
                } => {
                    let (index, count) = self
                        .counters
                        .last()
                        .map_or((0, 1), |counter| (counter.index, counter.count));
                    let number = if *reverse {
                        base + (count - 1 - index)
                    } else {
                        base + index
                    };
                    let width = *width;
                    let _ = write!(text, "{number:0width$}");
                }
                Part::Content => {
                    self.placed = true;
                    text.push_str(&self.content());
                }
            }
        }
        text
    }

    /// The text that is wrapped for the repeat that is being written: its line when each
    /// time takes one, and all of it otherwise.
    fn content(&self) -> String {
        let Some(lines) = self.wrapped else {
            return String::new();
        };
        match self.counters.iter().rev().find(|counter| counter.per_line) {
            Some(counter) => lines
                .get(counter.index)
                .map(|line| line.trim().to_owned())
                .unwrap_or_default(),
            None => lines.join("\n"),
        }
    }
}

/// Sets the attribute `name`, which keeps its place when it is there already.
fn set(attrs: &mut Vec<Attr>, name: &str, setting: Setting) {
    match attrs.iter_mut().find(|attr| attr.name == name) {
        Some(attr) => attr.setting = setting,
        None => attrs.push(Attr {
            name: name.to_owned(),
            setting,
        }),
    }
}

/// The number of words of `lorem` and `lorem20`.
fn lorem_words(name: &str) -> Option<usize> {
    let count = name.strip_prefix("lorem")?;
    if count.is_empty() {
        return Some(30);
    }
    count.parse().ok().filter(|words| *words > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(source: &str) -> Vec<Item> {
        Resolver::new(Syntax::Html, None)
            .resolve(&parse(source).unwrap())
            .unwrap()
    }

    fn tag(item: &Item) -> &Tag {
        match item {
            Item::Tag(tag) => tag,
            Item::Text(_) => panic!("a text"),
        }
    }

    fn attr<'a>(tag: &'a Tag, name: &str) -> Option<&'a Setting> {
        tag.attrs
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| &attr.setting)
    }

    #[test]
    fn a_repeat_makes_copies_that_count() {
        let items = resolved("li.item$*3");
        let classes: Vec<_> = items
            .iter()
            .map(|item| attr(tag(item), "class").cloned())
            .collect();
        assert_eq!(
            classes,
            [
                Some(Setting::Text("item1".into())),
                Some(Setting::Text("item2".into())),
                Some(Setting::Text("item3".into()))
            ]
        );
    }

    #[test]
    fn counts_pad_start_late_and_go_down() {
        let names = |source: &str| -> Vec<String> {
            resolved(source)
                .iter()
                .map(|item| tag(item).name.clone())
                .collect()
        };
        assert_eq!(names("x$$*3"), ["x01", "x02", "x03"]);
        assert_eq!(names("x$@-*3"), ["x3", "x2", "x1"]);
        assert_eq!(names("x$@3*3"), ["x3", "x4", "x5"]);
        assert_eq!(names("x$@-3*3"), ["x5", "x4", "x3"]);
    }

    #[test]
    fn a_count_follows_the_repeat_it_is_inside_of() {
        let items = resolved("ul>li*2>a.x$");
        let ul = tag(&items[0]);
        let inner: Vec<_> = ul
            .children
            .iter()
            .map(|li| attr(tag(&tag(li).children[0]), "class").cloned())
            .collect();
        assert_eq!(
            inner,
            [
                Some(Setting::Text("x1".into())),
                Some(Setting::Text("x2".into()))
            ]
        );
    }

    #[test]
    fn a_name_that_is_left_out_comes_from_the_element_around() {
        let names = |source: &str| -> String {
            let items = resolved(source);
            tag(&tag(&items[0]).children[0]).name.clone()
        };
        assert_eq!(names("ul>.x"), "li");
        assert_eq!(names("table>.x"), "tr");
        assert_eq!(names("tr>.x"), "td");
        assert_eq!(names("select>.x"), "option");
        assert_eq!(names("p>.x"), "span");
        assert_eq!(names("section>.x"), "div");
        assert_eq!(tag(&resolved("#a")[0]).name, "div");
    }

    #[test]
    fn a_name_that_stands_for_more_brings_its_attributes() {
        let items = resolved("input:c.big");
        let input = tag(&items[0]);
        assert_eq!(input.name, "input");
        let names: Vec<_> = input.attrs.iter().map(|attr| attr.name.as_str()).collect();
        assert_eq!(names, ["type", "name", "id", "class"]);
        assert_eq!(attr(input, "type"), Some(&Setting::Text("checkbox".into())));
    }

    #[test]
    fn an_attribute_that_is_set_again_keeps_its_place() {
        let items = resolved("a[href=x]");
        let a = tag(&items[0]);
        assert_eq!(a.attrs.len(), 1);
        assert_eq!(attr(a, "href"), Some(&Setting::Text("x".into())));
    }

    #[test]
    fn classes_add_up_and_boolean_attributes_have_no_value() {
        let items = resolved("button.a.b[disabled]");
        let button = tag(&items[0]);
        assert_eq!(attr(button, "class"), Some(&Setting::Text("a b".into())));
        assert_eq!(attr(button, "disabled"), Some(&Setting::Bare));
    }

    #[test]
    fn a_text_that_stands_alone_is_not_an_element() {
        assert_eq!(resolved("{hello}"), [Item::Text("hello".into())]);
    }

    #[test]
    fn lorem_is_text_and_counts_its_words() {
        let items = resolved("p>lorem5");
        let Item::Text(text) = &tag(&items[0]).children[0] else {
            panic!("a text")
        };
        assert_eq!(text.split_whitespace().count(), 5);
    }

    #[test]
    fn a_plus_at_the_end_adds_the_child_that_suits() {
        let items = resolved("table+");
        let tr = tag(&tag(&items[0]).children[0]);
        assert_eq!(tr.name, "tr");
        assert_eq!(tag(&tr.children[0]).name, "td");
    }

    #[test]
    fn a_wrapped_text_goes_to_the_last_element_of_the_deepest_chain() {
        let lines = ["one".to_owned(), "two".to_owned()];
        let nodes = parse("div>ul>li").unwrap();
        let items = Resolver::new(Syntax::Html, Some(&lines))
            .resolve(&nodes)
            .unwrap();
        let li = tag(&tag(&tag(&items[0]).children[0]).children[0]);
        assert_eq!(li.children, [Item::Text("one\ntwo".into())]);
    }

    #[test]
    fn a_star_wraps_each_line_in_a_copy() {
        let lines = ["one".to_owned(), " two ".to_owned()];
        let nodes = parse("ul>li*").unwrap();
        let items = Resolver::new(Syntax::Html, Some(&lines))
            .resolve(&nodes)
            .unwrap();
        let ul = tag(&items[0]);
        let texts: Vec<_> = ul
            .children
            .iter()
            .map(|li| tag(li).children.clone())
            .collect();
        assert_eq!(
            texts,
            [
                vec![Item::Text("one".into())],
                vec![Item::Text("two".into())]
            ]
        );
    }

    #[test]
    fn the_marker_puts_the_wrapped_text_where_it_is_written() {
        let lines = ["go".to_owned()];
        let nodes = parse("a[href=$#]{link}").unwrap();
        let items = Resolver::new(Syntax::Html, Some(&lines))
            .resolve(&nodes)
            .unwrap();
        let a = tag(&items[0]);
        assert_eq!(attr(a, "href"), Some(&Setting::Text("go".into())));
        assert_eq!(a.children, [Item::Text("link".into())]);
    }

    #[test]
    fn too_many_elements_are_refused() {
        let nodes = parse("(a*500)*500").unwrap();
        assert_eq!(
            Resolver::new(Syntax::Html, None).resolve(&nodes),
            Err(Error::TooLarge)
        );
    }
}
