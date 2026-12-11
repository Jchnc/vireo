//! Completion in stylesheets: CSS, SCSS, Sass and Less.
//!
//! The text before the cursor is read once, left to right, to know which blocks are open, where
//! the statement under the cursor begins and which parentheses are open in it. From those, and
//! from the statement itself, the place of the cursor follows: the name of a property, a value,
//! a selector, the name of an at-rule or what one takes.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::OnceLock,
};

use regex::Regex;

use super::css_data::{
    ANGLE_UNITS, AT_RULES, COLOR_FUNCTIONS, COLORS, EASINGS, GLOBALS, GROUPS, IMAGE_FUNCTIONS,
    LENGTH_UNITS, LESS_AT_RULES, LESS_FUNCTIONS, MEDIA_FEATURES, MEDIA_VALUES, MEDIA_WORDS,
    OTHER_UNITS, PROPERTIES, PSEUDO_CLASSES, PSEUDO_ELEMENTS, SASS_AT_RULES, SCSS_FUNCTIONS,
    TIME_UNITS, VALUE_FUNCTIONS,
};
use super::css_docs::{description, syntax};
use super::{Dialect, Kind, Suggestion, html_data, word_start, words};

// ---- reading the text before the cursor ----

/// What the cursor is inside of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    Code,
    Comment,
    String,
}

/// A block that is open: what stood before its `{`.
struct Block {
    prelude: String,
}

/// A parenthesis that is open in the statement.
struct Paren {
    /// Where it opens.
    open: usize,
    /// The name just before it: `var` in `var(`, or `:not` for a pseudo-class.
    name: String,
    /// Whether it is the `#{` or `@{` of an interpolation, which a `}` closes.
    interpolation: bool,
}

struct Scan {
    blocks: Vec<Block>,
    /// Where the statement under the cursor starts.
    start: usize,
    parens: Vec<Paren>,
    inside: Inside,
}

/// Reads `head`, the text before the cursor.
fn scan(dialect: Dialect, head: &str) -> Scan {
    let bytes = head.as_bytes();
    let mut scan = Scan {
        blocks: Vec::new(),
        start: 0,
        parens: Vec::new(),
        inside: Inside::Code,
    };
    let line_comments = dialect != Dialect::Css;
    let braces = dialect != Dialect::Sass;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        let in_url = scan.parens.last().is_some_and(|paren| paren.name == "url");
        match byte {
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let Some(end) = head[i + 2..].find("*/") else {
                    scan.inside = Inside::Comment;
                    return scan;
                };
                i += end + 4;
                continue;
            }
            b'/' if line_comments && !in_url && bytes.get(i + 1) == Some(&b'/') => {
                let Some(end) = head[i..].find('\n') else {
                    scan.inside = Inside::Comment;
                    return scan;
                };
                i += end;
                continue;
            }
            b'"' | b'\'' => {
                let quote = byte;
                let mut j = i + 1;
                loop {
                    match bytes.get(j) {
                        None | Some(b'\n') => {
                            scan.inside = Inside::String;
                            return scan;
                        }
                        Some(b'\\') => j += 2,
                        Some(&b) if b == quote => break,
                        Some(_) => j += 1,
                    }
                }
                i = j + 1;
                continue;
            }
            b'#' | b'@' if bytes.get(i + 1) == Some(&b'{') => {
                if (byte == b'#' && dialect != Dialect::Less)
                    || (byte == b'@' && dialect == Dialect::Less)
                {
                    scan.parens.push(Paren {
                        open: i,
                        name: String::new(),
                        interpolation: true,
                    });
                    i += 2;
                    continue;
                }
            }
            b'(' => {
                let name_start = name_before(head, i);
                scan.parens.push(Paren {
                    open: i,
                    name: head[name_start..i].to_ascii_lowercase(),
                    interpolation: false,
                });
            }
            b')' => {
                while let Some(paren) = scan.parens.pop() {
                    if !paren.interpolation {
                        break;
                    }
                }
            }
            b'{' if braces => {
                let prelude = head[scan.start..i].trim().to_owned();
                scan.blocks.push(Block { prelude });
                scan.start = i + 1;
                scan.parens.clear();
            }
            b'}' if braces => {
                if scan.parens.last().is_some_and(|paren| paren.interpolation) {
                    scan.parens.pop();
                } else {
                    scan.blocks.pop();
                    scan.start = i + 1;
                    scan.parens.clear();
                }
            }
            b';' if braces && scan.parens.is_empty() => scan.start = i + 1,
            _ => {}
        }
        i += 1;
    }
    scan
}

/// Where the name that ends at `end` begins, with a `:` or an `@` before it that belongs to
/// the name.
fn name_before(text: &str, end: usize) -> usize {
    let start = text[..end]
        .trim_end_matches(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .len();
    if text[..start].ends_with([':', '@']) {
        start - 1
    } else {
        start
    }
}

// ---- the tables, read ----

/// What else a property takes beside its keywords.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    Color,
    Image,
    Easing,
    Length,
    Number,
    Time,
    Angle,
}

struct Property {
    /// The words that are values of the property, with the kind each is.
    words: Vec<(String, Kind)>,
    takes: Vec<Takes>,
    /// The words and the kinds of the table as the syntax of the property writes them.
    syntax: String,
    /// What the details panel says of the property.
    documentation: Option<String>,
}

impl Property {
    fn takes(&self, what: Takes) -> bool {
        self.takes.contains(&what)
    }
}

struct Tables {
    properties: BTreeMap<&'static str, Property>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let groups: HashMap<_, _> = GROUPS.iter().copied().collect();
        let mut properties = BTreeMap::new();
        for line in PROPERTIES.lines() {
            let Some((name, spec)) = line.split_once('|') else {
                continue;
            };
            let mut property = Property {
                words: Vec::new(),
                takes: Vec::new(),
                syntax: String::new(),
                documentation: None,
            };
            let mut shown: Vec<String> = Vec::new();
            let mut pending: Vec<&str> = spec.split_whitespace().collect();
            pending.reverse();
            while let Some(word) = pending.pop() {
                if let Some(group) = word.strip_prefix('+') {
                    if let Some(members) = groups.get(group) {
                        pending.extend(members.split_whitespace().rev());
                    }
                } else if let Some(kind) = word.strip_prefix('<') {
                    shown.push(word.to_owned());
                    let takes = match kind.trim_end_matches('>') {
                        "color" => Takes::Color,
                        "image" => Takes::Image,
                        "easing" => Takes::Easing,
                        "length" => Takes::Length,
                        "number" => Takes::Number,
                        "time" => Takes::Time,
                        "angle" => Takes::Angle,
                        _ => continue,
                    };
                    property.takes.push(takes);
                } else if word.ends_with('(') {
                    shown.push(format!("{word})"));
                    property.words.push((word.to_owned(), Kind::Function));
                } else {
                    shown.push(word.to_owned());
                    property.words.push((word.to_owned(), Kind::Value));
                }
            }
            // A word that comes from two groups is written once.
            let mut seen = std::collections::HashSet::new();
            shown.retain(|word| seen.insert(word.clone()));
            property.syntax = shown.join(" | ");
            let keywords: Vec<&str> = property
                .words
                .iter()
                .filter(|(_, kind)| *kind == Kind::Value)
                .map(|(word, _)| word.as_str())
                .collect();
            property.documentation = documentation(name, &property.syntax, &keywords);
            properties.insert(name, property);
        }
        Tables { properties }
    })
}

/// What the details panel says of the property `name`: what it does, and the syntax of its value,
/// which is the table's own `derived` one unless the documentation writes it out more fully. A
/// property that has no line of text has no panel.
fn documentation(name: &str, derived: &str, keywords: &[&str]) -> Option<String> {
    let line = description(name)?;
    let syntax = match syntax(name) {
        Some(written) => written.replace("{words}", &keywords.join(" | ")),
        None => derived.to_owned(),
    };
    Some(if syntax.is_empty() {
        line
    } else {
        format!("{line}\n\n```\n{syntax}\n```")
    })
}

/// The keywords that the property `name` takes, in the order of the table, or `None` for a name
/// that is not a property.
pub(super) fn property_keywords(name: &str) -> Option<Vec<&'static str>> {
    let property = tables().properties.get(name)?;
    Some(
        property
            .words
            .iter()
            .filter(|(_, kind)| *kind == Kind::Value)
            .map(|(word, _)| word.as_str())
            .collect(),
    )
}

// ---- the names the document defines ----

struct Names {
    custom: BTreeMap<String, Option<String>>,
    variables: BTreeMap<String, Option<String>>,
    mixins: BTreeMap<String, Option<String>>,
    functions: BTreeMap<String, Option<String>>,
    placeholders: BTreeMap<String, Option<String>>,
}

struct Patterns {
    custom: Regex,
    dollar: Regex,
    at: Regex,
    mixin: Regex,
    sass_mixin: Regex,
    function: Regex,
    placeholder: Regex,
    less_mixin: Regex,
}

fn patterns() -> &'static Patterns {
    static PATTERNS: OnceLock<Patterns> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let make = |source: &str| Regex::new(source).expect("a pattern that is written here");
        Patterns {
            custom: make(r"(--[A-Za-z0-9_-]+)(?:\s*:\s*([^;{}\n]*))?"),
            dollar: make(r"(\$[A-Za-z_][A-Za-z0-9_-]*)(?:\s*:\s*([^;{}\n]*))?"),
            at: make(r"(?:^|[^A-Za-z0-9_@-])(@[A-Za-z_][A-Za-z0-9_-]*)(?:\s*:\s*([^;{}\n]*))?"),
            // The parameters are bounded: without a closing parenthesis, the search for one
            // would reach the end of the text for each name, however many of them there are.
            mixin: make(r"@mixin\s+([A-Za-z_][A-Za-z0-9_-]*)\s*(\([^)]{0,512}\))?"),
            sass_mixin: make(r"(?m)^[ \t]*=\s*([A-Za-z_][A-Za-z0-9_-]*)\s*(\([^)\n]*\))?"),
            function: make(r"@function\s+([A-Za-z_][A-Za-z0-9_-]*)\s*(\([^)]{0,512}\))?"),
            placeholder: make(r"(%[A-Za-z_][A-Za-z0-9_-]*)"),
            less_mixin: make(
                r"(?:^|[\s;{}])([.#][A-Za-z_][A-Za-z0-9_-]*)\s*(\([^)]*\))\s*(?:when\s[^{;]*)?\{",
            ),
        }
    })
}

/// A value that is short enough to be shown beside a name.
fn shown(value: Option<regex::Match<'_>>) -> Option<String> {
    let value = value?.as_str().trim();
    let value = value.trim_end_matches(['!', ' ']).trim();
    if value.is_empty() {
        return None;
    }
    Some(match value.char_indices().nth(40) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    })
}

impl Names {
    /// The names of `before` and `after`, the text around the word that is being typed, so that
    /// the word does not offer itself.
    fn read(dialect: Dialect, before: &str, after: &str) -> Self {
        let pattern = patterns();
        let mut names = Self {
            custom: BTreeMap::new(),
            variables: BTreeMap::new(),
            mixins: BTreeMap::new(),
            functions: BTreeMap::new(),
            placeholders: BTreeMap::new(),
        };
        for text in [before, after] {
            for found in pattern.custom.captures_iter(text) {
                let value = shown(found.get(2));
                let entry = names.custom.entry(found[1].to_owned()).or_default();
                *entry = entry.take().or(value);
            }
            let variable = match dialect {
                Dialect::Scss | Dialect::Sass => Some(&pattern.dollar),
                Dialect::Less => Some(&pattern.at),
                _ => None,
            };
            if let Some(variable) = variable {
                for found in variable.captures_iter(text) {
                    let name = found[1].to_owned();
                    if dialect == Dialect::Less && is_at_rule(&name) {
                        continue;
                    }
                    let value = shown(found.get(2));
                    let entry = names.variables.entry(name).or_default();
                    *entry = entry.take().or(value);
                }
            }
            if matches!(dialect, Dialect::Scss | Dialect::Sass) {
                for found in pattern.mixin.captures_iter(text) {
                    names.mixins.insert(
                        found[1].to_owned(),
                        found.get(2).map(|m| m.as_str().to_owned()),
                    );
                }
                for found in pattern.function.captures_iter(text) {
                    names.functions.insert(
                        found[1].to_owned(),
                        found.get(2).map(|m| m.as_str().to_owned()),
                    );
                }
                for found in pattern.placeholder.captures_iter(text) {
                    names.placeholders.entry(found[1].to_owned()).or_default();
                }
            }
            if dialect == Dialect::Sass {
                for found in pattern.sass_mixin.captures_iter(text) {
                    names.mixins.insert(
                        found[1].to_owned(),
                        found.get(2).map(|m| m.as_str().to_owned()),
                    );
                }
            }
            if dialect == Dialect::Less {
                for found in pattern.less_mixin.captures_iter(text) {
                    names.mixins.insert(
                        found[1].to_owned(),
                        found.get(2).map(|m| m.as_str().to_owned()),
                    );
                }
            }
        }
        names
    }
}

/// Whether `name`, with its `@`, is an at-rule rather than a variable of Less.
fn is_at_rule(name: &str) -> bool {
    name.starts_with("@-")
        || words(AT_RULES)
            .chain(words(LESS_AT_RULES))
            .any(|rule| rule == name)
        || matches!(name, "@else" | "@content" | "@namespace")
}

// ---- the place of the cursor ----

/// The blocks that hold declarations rather than rules, from the words that opened them.
fn holds_rules(prelude: &str) -> bool {
    let word = prelude
        .split(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("");
    matches!(
        word,
        "@media"
            | "@supports"
            | "@layer"
            | "@container"
            | "@document"
            | "@scope"
            | "@starting-style"
            | "@keyframes"
            | "@-webkit-keyframes"
            | "@-moz-keyframes"
    )
}

/// Everything the completion of one request works from.
struct Request<'a> {
    dialect: Dialect,
    text: &'a str,
    offset: usize,
    trigger: Option<char>,
}

pub(super) fn complete(
    dialect: Dialect,
    text: &str,
    offset: usize,
    trigger: Option<char>,
) -> Vec<Suggestion> {
    let request = Request {
        dialect,
        text,
        offset,
        trigger,
    };
    let (scan, in_block) = read(dialect, &text[..offset]);
    if scan.inside != Inside::Code {
        return Vec::new();
    }
    request.statement(&scan, in_block)
}

/// Reads `head`, the text before the cursor, and tells whether the cursor is in a block that
/// holds declarations.
fn read(dialect: Dialect, head: &str) -> (Scan, bool) {
    if dialect == Dialect::Sass {
        // The indented syntax has no braces: a line is a statement, and a line that is
        // indented is in a block.
        let line = head.rfind('\n').map_or(0, |at| at + 1);
        let mut scan = scan(dialect, &head[line..]);
        scan.start += line;
        for paren in &mut scan.parens {
            paren.open += line;
        }
        let indented = head[line..].starts_with([' ', '\t']);
        (scan, indented)
    } else {
        let scan = scan(dialect, head);
        let in_block = match scan.blocks.last() {
            None => false,
            Some(block) => scan.blocks.len() > 1 || !holds_rules(&block.prelude),
        };
        (scan, in_block)
    }
}

/// Where the statement that the cursor is in starts, when the cursor is in a block of
/// declarations, outside of comments, strings and parentheses: where a declaration may be
/// written.
pub(super) fn declaration_start(dialect: Dialect, text: &str, offset: usize) -> Option<usize> {
    let (scan, in_block) = read(dialect, &text[..offset]);
    (in_block && scan.inside == Inside::Code && scan.parens.is_empty()).then_some(scan.start)
}

/// Whether `text` is the name of a property: letters, digits and hyphens, or a custom property.
fn is_property_name(text: &str) -> bool {
    let name = text.strip_prefix("--").unwrap_or(text);
    let name = name.strip_prefix('-').unwrap_or(name);
    !text.is_empty()
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || text.starts_with("--"))
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

impl Request<'_> {
    fn sass_like(&self) -> bool {
        matches!(self.dialect, Dialect::Scss | Dialect::Sass)
    }

    /// The suggestions for the statement that the cursor is in.
    fn statement(&self, scan: &Scan, in_block: bool) -> Vec<Suggestion> {
        let head = &self.text[..self.offset];
        let statement = &head[scan.start..];
        if let Some(paren) = scan.parens.last() {
            return self.in_parens(scan, paren, in_block);
        }
        let trimmed = statement.trim_start();
        let lead = scan.start + (statement.len() - trimmed.len());
        // A line of a block of Sass may start with the sign of a mixin.
        if self.dialect == Dialect::Sass && trimmed.starts_with('+') {
            return self.mixins(lead + 1);
        }
        if trimmed.starts_with('@') {
            return self.at_rule(trimmed, lead);
        }
        // A Less variable, an SCSS variable or a custom property is set to a value anywhere.
        if let Some(colon) = top_level_colon(trimmed) {
            let left = trimmed[..colon].trim();
            let after = &trimmed[colon + 1..];
            let sets_a_name = left.starts_with("--")
                || (self.sass_like() && left.starts_with('$'))
                || (self.dialect == Dialect::Less && left.starts_with('@'));
            let property_like = in_block
                && is_property_name(left)
                && (after.starts_with([' ', '\t'])
                    || after.is_empty()
                    || tables().properties.contains_key(left));
            if sets_a_name || property_like {
                let value_start = lead + colon + 1;
                return self.value(Some(left), value_start);
            }
            return self.selector(lead, in_block);
        }
        match trimmed.chars().next() {
            Some('.' | '#' | '&' | '[' | '>' | '+' | '~' | '*' | ':' | '%') => {
                self.selector(lead, in_block)
            }
            Some('$') if self.sass_like() => self.variables(word_start_with(head, '$')),
            Some(_) | None if in_block => self.property_names(trimmed),
            Some(_) => self.selector(lead, in_block),
            None => Vec::new(),
        }
    }

    // ---- a statement that starts with `@` ----

    /// The suggestions for a statement that starts with `@`: the name of an at-rule, what the
    /// rule takes, or the value of a variable of Less.
    fn at_rule(&self, trimmed: &str, lead: usize) -> Vec<Suggestion> {
        let name_end = trimmed[1..]
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_')))
            .map_or(trimmed.len(), |at| at + 1);
        let name = &trimmed[..name_end];
        let rest = &trimmed[name_end..];
        let less = self.dialect == Dialect::Less;
        if rest.is_empty() {
            // Still typing the name.
            let replace = lead..self.offset;
            let mut found = Vec::new();
            let rules = words(AT_RULES)
                .chain(self.rule_extras())
                .map(str::to_owned)
                .collect::<Vec<_>>();
            for rule in rules {
                found.push(Suggestion::new(rule, Kind::Keyword, replace.clone(), 0));
            }
            if less {
                let names = self.names(self.offset);
                for (variable, value) in &names.variables {
                    found.push(variable_suggestion(
                        variable,
                        value.as_ref(),
                        replace.clone(),
                    ));
                }
            }
            return found;
        }
        if less && rest.trim_start().starts_with(':') {
            // `@color: |`
            let colon = lead + name_end + (rest.len() - rest.trim_start().len());
            return self.value(Some(name), colon + 1);
        }
        let params = rest.trim_start();
        let params_start = self.offset - params.len();
        match name {
            "@include" if self.sass_like() => self.mixins(word_start(self.text, self.offset)),
            "@extend" if self.sass_like() => self.placeholders(),
            "@media" | "@container" => self.media_words(params, params_start),
            "@if" | "@else" | "@return" | "@each" | "@for" | "@while" | "@debug" | "@warn"
            | "@error"
                if self.sass_like() =>
            {
                self.value(None, params_start)
            }
            _ => Vec::new(),
        }
    }

    fn rule_extras(&self) -> impl Iterator<Item = &'static str> {
        let extra = match self.dialect {
            Dialect::Scss | Dialect::Sass => SASS_AT_RULES,
            Dialect::Less => LESS_AT_RULES,
            _ => "",
        };
        words(extra)
    }

    /// The words of a media query outside its parentheses.
    fn media_words(&self, params: &str, params_start: usize) -> Vec<Suggestion> {
        let start = word_start(self.text, self.offset);
        if start < params_start || params.ends_with(['(', ':']) {
            return Vec::new();
        }
        words(MEDIA_WORDS)
            .map(|word| Suggestion::new(word, Kind::Keyword, start..self.offset, 0))
            .collect()
    }

    // ---- inside parentheses ----

    fn in_parens(&self, scan: &Scan, paren: &Paren, in_block: bool) -> Vec<Suggestion> {
        let head = &self.text[..self.offset];
        let statement = head[scan.start..].trim_start();
        let inner = &head[paren.open + 1..];
        let outer_name = statement
            .split(|c: char| c.is_whitespace() || c == '(')
            .next();
        let at_rule = outer_name.filter(|name| name.starts_with('@'));
        let start = word_start(self.text, self.offset);
        match paren.name.as_str() {
            "url" => return Vec::new(),
            "var" if !inner.contains(',') => {
                let names = self.names(start);
                return names
                    .custom
                    .iter()
                    .map(|(name, value)| {
                        let mut found =
                            Suggestion::new(name.clone(), Kind::Variable, start..self.offset, 0);
                        if let Some(value) = value {
                            found = found.detail(value.clone());
                        }
                        found
                    })
                    .collect();
            }
            _ => {}
        }
        // The pseudo-classes that hold a selector.
        if paren.name.starts_with(':') {
            return self.selector(self.offset - word_len(head), in_block);
        }
        if at_rule.is_some_and(|rule| matches!(rule, "@media" | "@container" | "@supports"))
            && paren.name.is_empty()
        {
            return self.feature(inner, start);
        }
        if self.dialect == Dialect::Less && at_rule.is_none() && paren.name.starts_with('.') {
            return self.value(None, paren.open + 1);
        }
        // A function of a value; the property is the one the declaration is for.
        let property = self.declaration_property(scan);
        self.value(property.as_deref(), paren.open + 1)
    }

    /// The name of the property of the declaration that the statement is.
    fn declaration_property(&self, scan: &Scan) -> Option<String> {
        let statement = &self.text[scan.start..self.offset];
        let colon = top_level_colon_outside(statement)?;
        let left = statement[..colon].trim();
        is_property_name(left).then(|| left.to_owned())
    }

    /// The names and the words of a media feature in its parentheses.
    fn feature(&self, inner: &str, start: usize) -> Vec<Suggestion> {
        if let Some(colon) = inner.find(':') {
            let feature = inner[..colon].trim();
            return MEDIA_VALUES
                .iter()
                .filter(|(name, _)| *name == feature)
                .flat_map(|(_, values)| words(values))
                .map(|word| Suggestion::new(word, Kind::Value, start..self.offset, 0))
                .collect();
        }
        words(MEDIA_FEATURES)
            .map(|word| Suggestion::new(word, Kind::Property, start..self.offset, 0))
            .collect()
    }

    // ---- selectors ----

    fn selector(&self, statement_start: usize, in_block: bool) -> Vec<Suggestion> {
        let head = &self.text[..self.offset];
        let start = word_start(self.text, self.offset);
        let before = &head[..start];
        if before.ends_with("::") {
            return words(PSEUDO_ELEMENTS)
                .map(|word| pseudo(word, start..self.offset))
                .collect();
        }
        if before.ends_with(':') {
            let mut found: Vec<Suggestion> = words(PSEUDO_CLASSES)
                .map(|word| pseudo(word, start..self.offset))
                .collect();
            if self.dialect == Dialect::Less {
                found.push(Suggestion::new(
                    "extend",
                    Kind::Selector,
                    start..self.offset,
                    0,
                ));
            }
            return found;
        }
        // A mixin that Less calls is named like a class.
        if self.dialect == Dialect::Less
            && in_block
            && before.ends_with(['.', '#'])
            && head[statement_start..].trim_start().len() == head.len() - (start - 1)
        {
            return self.mixins(start - 1);
        }
        if before.ends_with(['.', '#', '%', '&', '[', '$', '@']) {
            return Vec::new();
        }
        // The start of a compound selector is a tag.
        let word = &head[start..];
        if word.is_empty() && self.trigger.is_some() {
            return Vec::new();
        }
        html_data::TAGS
            .split_whitespace()
            .map(|tag| Suggestion::new(tag, Kind::Tag, start..self.offset, 1))
            .collect()
    }

    // ---- property names ----

    fn property_names(&self, typed: &str) -> Vec<Suggestion> {
        let start = word_start(self.text, self.offset);
        if self
            .trigger
            .is_some_and(|c| !(c.is_alphanumeric() || c == '-'))
            && typed.is_empty()
        {
            return Vec::new();
        }
        let rest = &self.text[self.offset..];
        let line = rest.split('\n').next().unwrap_or("");
        // An existing property that is being edited keeps what follows it.
        let followed = line
            .trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_'))
            .trim_start()
            .starts_with(':');
        let colon_space = if self.dialect == Dialect::Sass {
            ": "
        } else {
            ": $1;"
        };
        tables()
            .properties
            .iter()
            .map(|(name, property)| {
                let found = Suggestion::new(*name, Kind::Property, start..self.offset, 0)
                    .documented(property.documentation.clone());
                if followed {
                    found
                } else {
                    found.insert(
                        format!("{name}{colon_space}"),
                        self.dialect != Dialect::Sass,
                    )
                }
            })
            .collect()
    }

    // ---- values ----

    /// The suggestions for a value of `property` whose text starts at `value_start`.
    fn value(&self, property: Option<&str>, value_start: usize) -> Vec<Suggestion> {
        let head = &self.text[..self.offset];
        let value_start = value_start.min(self.offset);
        let value = &head[value_start..];
        let start = word_start(self.text, self.offset);
        let before = &head[..start];
        // A color in hexadecimal has nothing to complete.
        if before.ends_with('#') {
            return Vec::new();
        }
        // A flag of the declaration.
        if before.ends_with('!') {
            let flags: &[&str] = if self.sass_like() {
                &["important", "default", "global"]
            } else {
                &["important"]
            };
            return flags
                .iter()
                .map(|flag| {
                    Suggestion::new(format!("!{flag}"), Kind::Keyword, start - 1..self.offset, 0)
                })
                .collect();
        }
        if before.ends_with('$') && self.sass_like() {
            return self.variables(start - 1);
        }
        if before.ends_with('@') && self.dialect == Dialect::Less {
            return self.variables(start - 1);
        }
        if before.ends_with('%') && self.sass_like() {
            return Vec::new();
        }
        let property_info = property.and_then(|name| tables().properties.get(name));
        // The units of a number that is being written.
        if let Some(units) = self.units(value, property_info) {
            return units;
        }
        // Nothing is offered where no word is begun and a character was typed: after a comma or
        // a parenthesis a list goes on, which the next letter completes.
        if self
            .trigger
            .is_some_and(|c| !matches!(c, ':' | '(' | '$' | '@' | '-' | '!'))
        {
            return Vec::new();
        }
        let range = start..self.offset;
        let mut found = Vec::new();
        let custom = property.is_none_or(|name| name.starts_with("--"));
        if let Some(info) = property_info {
            for (word, kind) in &info.words {
                found.push(word_suggestion(word, *kind, &range, 0));
            }
            if info.takes(Takes::Color) {
                Self::colors(&range, &mut found);
            }
            if info.takes(Takes::Image) {
                for function in words(IMAGE_FUNCTIONS) {
                    found.push(word_suggestion(function, Kind::Function, &range, 1));
                }
            }
            if info.takes(Takes::Easing) {
                for word in words(EASINGS) {
                    let kind = if word.ends_with('(') {
                        Kind::Function
                    } else {
                        Kind::Value
                    };
                    found.push(word_suggestion(word, kind, &range, 1));
                }
            }
        } else if custom {
            Self::colors(&range, &mut found);
            for function in words(IMAGE_FUNCTIONS) {
                found.push(word_suggestion(function, Kind::Function, &range, 2));
            }
        }
        for function in words(VALUE_FUNCTIONS) {
            found.push(word_suggestion(function, Kind::Function, &range, 2));
        }
        found.extend(self.dialect_functions(&range));
        if !custom || property_info.is_some() {
            for word in words(GLOBALS) {
                found.push(word_suggestion(word, Kind::Value, &range, 3));
            }
        }
        found
    }

    fn colors(range: &Range<usize>, found: &mut Vec<Suggestion>) {
        for color in words(COLORS) {
            found.push(Suggestion::new(color, Kind::Color, range.clone(), 1));
        }
        for function in words(COLOR_FUNCTIONS) {
            found.push(word_suggestion(function, Kind::Function, range, 1));
        }
    }

    /// The functions that the language of the file adds to those of CSS, and those it defines.
    fn dialect_functions(&self, range: &Range<usize>) -> Vec<Suggestion> {
        let mut found = Vec::new();
        let builtin = match self.dialect {
            Dialect::Scss | Dialect::Sass => SCSS_FUNCTIONS,
            Dialect::Less => LESS_FUNCTIONS,
            _ => "",
        };
        for function in words(builtin) {
            found.push(word_suggestion(function, Kind::Function, range, 2));
        }
        if self.sass_like() {
            let names = self.names(range.start);
            for (name, signature) in &names.functions {
                let mut suggestion =
                    Suggestion::new(name.clone(), Kind::Function, range.clone(), 0)
                        .insert(call_snippet(name, signature.as_deref()), true);
                if let Some(signature) = signature {
                    suggestion = suggestion.detail(signature.clone());
                }
                found.push(suggestion);
            }
        }
        found
    }

    /// Units for the number the cursor stands after, when some letters of a unit are typed.
    fn units(&self, value: &str, property: Option<&Property>) -> Option<Vec<Suggestion>> {
        let letters = value
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
            .len();
        let tail = &value[letters..];
        let number = &value[..letters];
        if tail.is_empty()
            || tail == "%"
            || !number.ends_with(|c: char| c.is_ascii_digit() || c == '.')
        {
            return None;
        }
        let digits = number
            .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
            .len();
        // A number that is part of a name, as in `h1` or `$col2`, is no number.
        let before_number = number[..digits].chars().next_back();
        if before_number.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '#' | '$' | '@'))
        {
            return None;
        }
        let range = self.offset - tail.len()..self.offset;
        let mut units: Vec<&str> = Vec::new();
        match property {
            Some(info)
                if [Takes::Length, Takes::Time, Takes::Angle, Takes::Number]
                    .iter()
                    .any(|what| info.takes(*what)) =>
            {
                if info.takes(Takes::Length) {
                    units.extend(words(LENGTH_UNITS));
                }
                if info.takes(Takes::Time) {
                    units.extend(words(TIME_UNITS));
                }
                if info.takes(Takes::Angle) {
                    units.extend(words(ANGLE_UNITS));
                }
            }
            _ => {
                units.extend(words(LENGTH_UNITS));
                units.extend(words(TIME_UNITS));
                units.extend(words(ANGLE_UNITS));
                units.extend(words(OTHER_UNITS));
            }
        }
        Some(
            units
                .into_iter()
                .map(|unit| Suggestion::new(unit, Kind::Unit, range.clone(), 0))
                .collect(),
        )
    }

    // ---- names of the document ----

    fn names(&self, word_from: usize) -> Names {
        let word_from = word_from.min(self.offset);
        Names::read(
            self.dialect,
            &self.text[..word_from],
            &self.text[self.offset..],
        )
    }

    /// The variables of the document, written from `from`, where the sign is.
    fn variables(&self, from: usize) -> Vec<Suggestion> {
        let names = self.names(from);
        let mut found: Vec<Suggestion> = names
            .variables
            .iter()
            .map(|(name, value)| variable_suggestion(name, value.as_ref(), from..self.offset))
            .collect();
        found.extend(names.custom.iter().map(|(name, value)| {
            let mut suggestion =
                Suggestion::new(format!("var({name})"), Kind::Variable, from..self.offset, 1);
            if let Some(value) = value {
                suggestion = suggestion.detail(value.clone());
            }
            suggestion
        }));
        found
    }

    /// The mixins of the document, from `from`: their names, to be called.
    fn mixins(&self, from: usize) -> Vec<Suggestion> {
        let names = self.names(from);
        let range = from..self.offset;
        names
            .mixins
            .iter()
            .map(|(name, signature)| {
                let mut found = Suggestion::new(name.clone(), Kind::Mixin, range.clone(), 0);
                if self.dialect == Dialect::Less {
                    found = found.insert(format!("{name}();"), false);
                } else if signature
                    .as_ref()
                    .is_some_and(|sig| !sig.trim_matches(['(', ')']).trim().is_empty())
                {
                    found = found.insert(call_snippet(name, signature.as_deref()), true);
                }
                if let Some(signature) = signature {
                    found = found.detail(signature.clone());
                }
                found
            })
            .collect()
    }

    /// The placeholders of the document, to be extended.
    fn placeholders(&self) -> Vec<Suggestion> {
        let start = word_start_with(&self.text[..self.offset], '%');
        let names = self.names(start);
        names
            .placeholders
            .keys()
            .map(|name| Suggestion::new(name.clone(), Kind::Mixin, start..self.offset, 0))
            .collect()
    }
}

// ---- small things ----

/// The start of the word that ends at the cursor, with the `sign` before it when there is one.
fn word_start_with(head: &str, sign: char) -> usize {
    let start = word_start(head, head.len());
    if head[..start].ends_with(sign) {
        start - 1
    } else {
        start
    }
}

/// How many bytes the word that ends `head` has.
fn word_len(head: &str) -> usize {
    head.len() - word_start(head, head.len())
}

fn word_suggestion(word: &str, kind: Kind, range: &Range<usize>, group: u8) -> Suggestion {
    match word.strip_suffix('(') {
        Some(name) => Suggestion::new(name, Kind::Function, range.clone(), group)
            .insert(format!("{name}($1)"), true),
        None => Suggestion::new(word, kind, range.clone(), group),
    }
}

fn pseudo(word: &str, range: Range<usize>) -> Suggestion {
    match word.strip_suffix('(') {
        Some(name) => {
            Suggestion::new(name, Kind::Selector, range, 0).insert(format!("{name}($1)"), true)
        }
        None => Suggestion::new(word, Kind::Selector, range, 0),
    }
}

fn variable_suggestion(name: &str, value: Option<&String>, range: Range<usize>) -> Suggestion {
    let found = Suggestion::new(name, Kind::Variable, range, 0);
    match value {
        Some(value) => found.detail(value.clone()),
        None => found,
    }
}

/// How a function or a mixin with the parameters `signature` is called: with a place to type
/// the first argument in, when it takes any.
fn call_snippet(name: &str, signature: Option<&str>) -> String {
    let takes =
        signature.is_some_and(|signature| !signature.trim_matches(['(', ')']).trim().is_empty());
    if takes {
        format!("{name}($1)")
    } else {
        name.to_owned()
    }
}

/// The place of the first `:` of `text` that is not inside parentheses, brackets or strings, or
/// of a pseudo-class: one that has a letter right after it and a name before it that is no
/// property is left to the caller.
fn top_level_colon(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (at, c) in text.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[') => depth += 1,
            (None, ')' | ']') => depth = depth.saturating_sub(1),
            (None, ':') if depth == 0 => return Some(at),
            _ => {}
        }
    }
    None
}

/// The first `:` of a declaration before the cursor, ignoring those inside parentheses.
fn top_level_colon_outside(text: &str) -> Option<usize> {
    top_level_colon(text.trim_start()).map(|at| at + (text.len() - text.trim_start().len()))
}

#[cfg(test)]
mod docs_tests {
    use super::*;

    #[test]
    fn every_property_says_what_it_does_and_how_its_value_is_written() {
        let missing: Vec<_> = tables()
            .properties
            .iter()
            .filter(|(_, property)| property.documentation.is_none())
            .map(|(name, _)| *name)
            .collect();
        assert!(missing.is_empty(), "no documentation: {missing:?}");
        for (name, property) in &tables().properties {
            let text = property.documentation.as_deref().expect(name);
            let (line, rest) = text.split_once("\n\n```\n").expect(name);
            assert!(!line.contains('\n') && !line.is_empty(), "{name}");
            assert!(rest.ends_with("\n```"), "{name}");
            let syntax = rest.trim_end_matches("\n```");
            assert!(!syntax.is_empty() && !syntax.contains("{words}"), "{name}");
        }
    }

    #[test]
    fn a_length_is_never_written_without_saying_whether_a_percentage_goes_too() {
        // The table only says that a property takes a length; the syntax says how.
        let loose: Vec<_> = property_names()
            .into_iter()
            .filter(|(name, property)| property.takes(Takes::Length) && syntax(name).is_none())
            .map(|(name, _)| name)
            .collect();
        assert!(loose.is_empty(), "these take a length: {loose:?}");
    }

    #[test]
    fn what_the_documentation_describes_is_a_property_of_the_tables() {
        let known = &tables().properties;
        for (table, label) in [
            (super::super::css_docs::described(), "described"),
            (super::super::css_docs::written(), "written"),
        ] {
            for name in table {
                assert!(
                    known.contains_key(name) || description(name).is_some() && name.contains('-'),
                    "{label}: `{name}` is not a property"
                );
            }
        }
    }

    fn property_names() -> Vec<(&'static str, &'static Property)> {
        tables().properties.iter().map(|(k, v)| (*k, v)).collect()
    }
}
