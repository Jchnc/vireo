//! A parsed snippet turned into the text to insert and the places to type.

use std::collections::{BTreeMap, HashMap};

use super::parse::{Node, RawTransform};
use super::transform;
use super::variables;
use super::{Expansion, TabStop};

/// How deep defaults may refer to each other before the text is cut short.
const MAX_DEPTH: usize = 32;

/// The most text a snippet is expanded to. Defaults that mirror each other multiply, so a short
/// snippet can ask for more text than a machine has; what is past the limit is left out.
const MAX_OUTPUT: usize = 1 << 20;

/// The most pieces of a snippet that are written, however short they are: mirrors of nothing
/// take no text but do take a place each.
const MAX_STEPS: usize = 100_000;

/// Expands `nodes`, asking `resolve` for the value of each variable.
pub(super) fn expand(nodes: &[Node], resolve: &dyn Fn(&str) -> Option<String>) -> Expansion {
    let mut expander = Expander {
        resolve,
        defaults: HashMap::new(),
        options: HashMap::new(),
        out: String::new(),
        numbered: BTreeMap::new(),
        named: Vec::new(),
        active: Vec::new(),
        steps: 0,
    };
    expander.collect(nodes);
    expander.emit(nodes, 0);
    expander.finish()
}

struct Expander<'a> {
    resolve: &'a dyn Fn(&str) -> Option<String>,
    /// What a stop is filled with where it has no text of its own: that of
    /// the first placeholder with some.
    defaults: HashMap<u32, &'a [Node]>,
    /// The options of the first choice of each stop.
    options: HashMap<u32, &'a [String]>,
    out: String,
    numbered: BTreeMap<u32, TabStop>,
    /// Stops made of variables nothing could fill, in the order met.
    named: Vec<TabStop>,
    /// Stops being written, which cannot be written again inside themselves.
    active: Vec<u32>,
    /// How many pieces were written.
    steps: usize,
}

impl<'a> Expander<'a> {
    /// Finds the defaults and options of the stops, in reading order.
    fn collect(&mut self, nodes: &'a [Node]) {
        for node in nodes {
            match node {
                Node::Placeholder(index, children) => {
                    if !children.is_empty() {
                        self.defaults.entry(*index).or_insert(children);
                    }
                    self.collect(children);
                }
                Node::Choice(index, options) => {
                    self.options.entry(*index).or_insert(options);
                }
                Node::Variable {
                    default: Some(children),
                    ..
                } => self.collect(children),
                Node::Text(_) | Node::Tabstop(_) | Node::Variable { .. } => {}
            }
        }
    }

    fn emit(&mut self, nodes: &'a [Node], depth: usize) {
        for node in nodes {
            if self.out.len() >= MAX_OUTPUT || self.steps >= MAX_STEPS {
                return;
            }
            self.steps += 1;
            match node {
                Node::Text(text) => self.out.push_str(text),
                Node::Tabstop(index) | Node::Choice(index, _) => self.stop(*index, None, depth),
                Node::Placeholder(index, children) => self.stop(*index, Some(children), depth),
                Node::Variable {
                    name,
                    default,
                    transform,
                } => self.variable(name, default.as_deref(), transform.as_ref(), depth),
            }
        }
    }

    /// Writes stop `index` with `own` as its text, or what the other
    /// occurrences of the stop say when it has none.
    fn stop(&mut self, index: u32, own: Option<&'a [Node]>, depth: usize) {
        if depth > MAX_DEPTH || self.active.contains(&index) {
            return;
        }
        let start = self.out.len();
        self.active.push(index);
        match own.filter(|children| !children.is_empty()) {
            Some(children) => self.emit(children, depth + 1),
            None => self.fill(index, depth),
        }
        self.active.pop();
        let range = start..self.out.len();
        let options = self.options.get(&index).copied().unwrap_or_default();
        let stop = self.numbered.entry(index).or_default();
        stop.ranges.push(range);
        if stop.choices.is_empty() {
            stop.choices = options.to_vec();
        }
    }

    /// The text a stop has without any of its own.
    fn fill(&mut self, index: u32, depth: usize) {
        if let Some(children) = self.defaults.get(&index).copied() {
            self.emit(children, depth + 1);
        } else if let Some(first) = self.options.get(&index).and_then(|options| options.first()) {
            self.out.push_str(first);
        }
    }

    fn variable(
        &mut self,
        name: &str,
        default: Option<&'a [Node]>,
        transform: Option<&RawTransform>,
        depth: usize,
    ) {
        let value = (self.resolve)(name).filter(|value| !value.is_empty());
        if let Some(value) = value {
            let value = transform.map_or(value.clone(), |raw| transform::apply(raw, &value));
            self.out.push_str(&value);
        } else if let Some(children) = default.filter(|_| depth <= MAX_DEPTH) {
            self.emit(children, depth + 1);
        } else if variables::is_known(name) {
            // Known, but without a value here: nothing, or what the
            // transform makes of nothing.
            if let Some(raw) = transform {
                self.out.push_str(&transform::apply(raw, ""));
            }
        } else {
            // The name of a variable nothing knows is a place to type.
            let start = self.out.len();
            self.out.push_str(name);
            self.named.push(TabStop::at(start..self.out.len()));
        }
    }

    /// The text, with the stops in the order Tab visits them: the numbered
    /// ones, those of unknown variables, and `$0` or the end of the text.
    fn finish(mut self) -> Expansion {
        let last = self.numbered.remove(&0);
        let mut stops: Vec<TabStop> = self.numbered.into_values().collect();
        stops.extend(self.named);
        match last {
            Some(last) => stops.push(last),
            None if !stops.is_empty() => stops.push(TabStop::at(self.out.len()..self.out.len())),
            None => {}
        }
        Expansion {
            text: self.out,
            stops,
        }
    }
}
