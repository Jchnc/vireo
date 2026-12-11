//! Completion in HTML: element names, attributes and what they take, closing tags and character
//! references, with the stylesheet completion inside `<style>` elements and `style` attributes.

use std::{
    collections::{BTreeSet, HashMap},
    sync::OnceLock,
};

use regex::Regex;

use super::html_data::{
    ARIA_ATTRIBUTES, ATTRIBUTES, BOOLEAN_ATTRIBUTES, ENTITIES, EVENT_ATTRIBUTES, GLOBAL_ATTRIBUTES,
    RAW_TEXT, TAGS, VALUES, VOID,
};
use super::{Dialect, Kind, Suggestion, css, raw_text_end, word_start, words};

/// Where the cursor is in the markup.
enum Place {
    /// In text, between elements.
    Text,
    /// In a comment, a declaration, or somewhere nothing is offered.
    Nothing,
    /// In the name of an element, which begins at `start`.
    TagName { start: usize, closing: bool },
    /// In a start tag, where the name of an attribute may be written.
    Attributes { tag: String, present: Vec<String> },
    /// In the value of an attribute that begins at `start`.
    Value {
        tag: String,
        name: String,
        start: usize,
    },
    /// In the text of an element that holds no markup.
    Raw { tag: String, start: usize },
}

struct Scan {
    /// The elements that are open, the outermost first.
    open: Vec<String>,
    place: Place,
}

fn name_len(text: &str) -> usize {
    text.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
        .unwrap_or(text.len())
}

fn skip_space(text: &str, from: usize) -> usize {
    from + text[from..].len() - text[from..].trim_start().len()
}

/// What reading a start tag came to.
enum Tag {
    /// The tag ended, and the text goes on at `next`.
    Ended { next: usize, self_closing: bool },
    /// The text before the cursor ends inside the tag.
    Cursor(Place),
}

/// Reads the start tag of `tag` whose name ends at `from`, the attributes that follow it and
/// its end.
fn start_tag(head: &str, from: usize, tag: &str) -> Tag {
    let bytes = head.as_bytes();
    let len = head.len();
    let space = |byte: u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
    let mut present = Vec::new();
    let mut at = from;
    loop {
        at = skip_space(head, at);
        let attributes = |present| {
            Tag::Cursor(Place::Attributes {
                tag: tag.to_owned(),
                present,
            })
        };
        if at >= len {
            return attributes(present);
        }
        match bytes[at] {
            b'>' => {
                return Tag::Ended {
                    next: at + 1,
                    self_closing: false,
                };
            }
            b'/' if bytes.get(at + 1) == Some(&b'>') => {
                return Tag::Ended {
                    next: at + 2,
                    self_closing: true,
                };
            }
            b'/' => {
                at += 1;
                continue;
            }
            _ => {}
        }
        let name_start = at;
        while at < len && !(space(bytes[at]) || matches!(bytes[at], b'=' | b'>' | b'/')) {
            at += 1;
        }
        let attribute = head[name_start..at].to_ascii_lowercase();
        if at >= len {
            return attributes(present);
        }
        let after_name = skip_space(head, at);
        if bytes.get(after_name) != Some(&b'=') {
            present.push(attribute);
            at = after_name;
            continue;
        }
        let value = skip_space(head, after_name + 1);
        let value_at = |start| {
            Tag::Cursor(Place::Value {
                tag: tag.to_owned(),
                name: attribute.clone(),
                start,
            })
        };
        if value >= len {
            return value_at(value);
        }
        let end = if matches!(bytes[value], b'"' | b'\'') {
            let quote = bytes[value] as char;
            match head[value + 1..].find(quote) {
                Some(end) => value + 1 + end + 1,
                None => return value_at(value + 1),
            }
        } else {
            let end = head[value..]
                .find(|c: char| c.is_ascii_whitespace() || c == '>')
                .map_or(len, |end| value + end);
            if end >= len {
                return value_at(value);
            }
            end
        };
        present.push(attribute);
        at = end;
    }
}

/// Reads `head`, the text before the cursor, for the elements that are open and the place of
/// the cursor.
fn scan(head: &str) -> Scan {
    let bytes = head.as_bytes();
    let len = head.len();
    let mut open: Vec<String> = Vec::new();
    // How many of them have each name, so that an end tag of a name that is not open is known to
    // close nothing without looking through them all.
    let mut counts: HashMap<String, usize> = HashMap::new();
    let finish = |open: Vec<String>, place: Place| Scan { open, place };
    let mut i = 0;
    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &head[i..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let Some(end) = body.find("-->") else {
                return finish(open, Place::Nothing);
            };
            i += 4 + end + 3;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            let Some(end) = rest.find('>') else {
                return finish(open, Place::Nothing);
            };
            i += end + 1;
            continue;
        }
        if let Some(after) = rest.strip_prefix("</") {
            let name = name_len(after);
            let tail = &after[name..];
            let Some(end) = tail.find('>') else {
                let place = if tail.trim().is_empty() {
                    Place::TagName {
                        start: i + 2,
                        closing: true,
                    }
                } else {
                    Place::Nothing
                };
                return finish(open, place);
            };
            let closed = after[..name].to_ascii_lowercase();
            if counts.get(&closed).is_some_and(|open| *open > 0)
                && let Some(at) = open.iter().rposition(|open| *open == closed)
            {
                for gone in open.drain(at..) {
                    if let Some(count) = counts.get_mut(&gone) {
                        *count -= 1;
                    }
                }
            }
            i += 2 + name + end + 1;
            continue;
        }
        if !rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            i += 1;
            continue;
        }
        let name_end = 1 + name_len(&rest[1..]);
        let tag = rest[1..name_end].to_ascii_lowercase();
        if i + name_end == len {
            let place = Place::TagName {
                start: i + 1,
                closing: false,
            };
            return finish(open, place);
        }
        let (next, self_closing) = match start_tag(head, i + name_end, &tag) {
            Tag::Ended { next, self_closing } => (next, self_closing),
            Tag::Cursor(place) => return finish(open, place),
        };
        i = next;
        if self_closing {
            continue;
        }
        if words(RAW_TEXT).any(|raw| raw == tag) {
            let Some(end) = raw_text_end(&head[next..], &tag) else {
                return finish(open, Place::Raw { tag, start: next });
            };
            let Some(close) = head[next + end..].find('>') else {
                return finish(open, Place::Nothing);
            };
            i = next + end + close + 1;
            continue;
        }
        if !words(VOID).any(|void| void == tag) {
            *counts.entry(tag.clone()).or_default() += 1;
            open.push(tag);
        }
    }
    finish(open, Place::Text)
}

/// Where the cursor is, for what is written there that is not an element.
pub(super) enum Spot {
    /// In the text between elements, where markup may be written.
    Text,
    /// In the text of a `<style>` element, which starts at the byte given.
    Style(usize),
    /// Anywhere else.
    Elsewhere,
}

/// Where the cursor is, at the end of `head`.
pub(super) fn spot(head: &str) -> Spot {
    match scan(head).place {
        Place::Text => Spot::Text,
        Place::Raw { tag, start } if tag == "style" => Spot::Style(start),
        _ => Spot::Elsewhere,
    }
}

pub(super) fn complete(text: &str, offset: usize, trigger: Option<char>) -> Vec<Suggestion> {
    let head = &text[..offset];
    let scan = scan(head);
    match scan.place {
        Place::Nothing => Vec::new(),
        Place::Raw { tag, start } => {
            if tag != "style" {
                return Vec::new();
            }
            let mut found = css::complete(Dialect::Css, &text[start..], offset - start, trigger);
            for suggestion in &mut found {
                suggestion.replace =
                    suggestion.replace.start + start..suggestion.replace.end + start;
            }
            found
        }
        Place::TagName {
            start,
            closing: true,
        } => closing_tags(text, offset, start - 2, &scan.open),
        Place::TagName {
            start,
            closing: false,
        } => tag_names(text, offset, start),
        Place::Attributes { tag, present } => attributes(text, offset, &tag, &present),
        Place::Value { tag, name, start } => value(text, offset, trigger, &tag, &name, start),
        Place::Text => in_text(text, offset, trigger, &scan.open),
    }
}

/// What follows the cursor, to see whether the tag is already closed.
fn next_char(text: &str, offset: usize) -> Option<char> {
    text[offset..].chars().next()
}

// ---- element names ----

fn tag_names(text: &str, offset: usize, start: usize) -> Vec<Suggestion> {
    let closed = next_char(text, offset).is_some_and(|c| c == '>' || c == '/' || c.is_whitespace());
    words(TAGS)
        .map(|tag| {
            let found = Suggestion::new(tag, Kind::Tag, start..offset, 0);
            if closed {
                found
            } else if words(VOID).any(|void| void == tag) {
                found.insert(format!("{tag}>"), false)
            } else {
                found.insert(format!("{tag}>$0</{tag}>"), true)
            }
        })
        .collect()
}

/// The end tags of the elements that are open, the innermost first.
fn closing_tags(text: &str, offset: usize, start: usize, open: &[String]) -> Vec<Suggestion> {
    let semi = if next_char(text, offset) == Some('>') {
        ""
    } else {
        ">"
    };
    let mut seen = BTreeSet::new();
    open.iter()
        .rev()
        .filter(|tag| seen.insert(tag.as_str()))
        .enumerate()
        .map(|(rank, tag)| {
            // The closest element sorts first.
            let found = Suggestion::new(format!("</{tag}>"), Kind::Tag, start..offset, 0);
            let mut found = found.insert(format!("</{tag}{semi}"), false);
            found.sort = format!("{rank:03}");
            found
        })
        .collect()
}

/// How many elements named `tag` the text opens and closes, which tells whether one is left
/// open.
fn left_open(rest: &str, tag: &str) -> i64 {
    let lower = rest.to_ascii_lowercase();
    let mut balance = 0i64;
    let open = format!("<{tag}");
    let close = format!("</{tag}");
    let mut at = 0;
    while let Some(found) = lower[at..].find('<') {
        let from = at + found;
        let tail = &lower[from..];
        if tail.starts_with(&close)
            && !tail[close.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
        {
            balance -= 1;
        } else if tail.starts_with(&open)
            && !tail[open.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '-')
        {
            balance += 1;
        }
        at = from + 1;
    }
    balance
}

// ---- text ----

fn in_text(text: &str, offset: usize, trigger: Option<char>, open: &[String]) -> Vec<Suggestion> {
    let head = &text[..offset];
    // A character reference.
    let start = word_start(head, offset);
    if head[..start].ends_with('&') {
        return ENTITIES
            .iter()
            .map(|(name, shown)| {
                Suggestion::new(format!("&{name};"), Kind::Value, start - 1..offset, 0)
                    .detail(*shown)
            })
            .collect();
    }
    // The end tag of the element that was just opened, when nothing closes it.
    if trigger == Some('>')
        && head.ends_with('>')
        && let (Some(tag), Some(from)) = (open.last(), head.rfind('<'))
        && head[from + 1..]
            .to_ascii_lowercase()
            .starts_with(tag.as_str())
        && head[from..].matches('>').count() == 1
        && left_open(&text[from..], tag) > 0
    {
        return vec![
            Suggestion::new(format!("</{tag}>"), Kind::Tag, offset..offset, 0)
                .insert(format!("$0</{tag}>"), true),
        ];
    }
    Vec::new()
}

// ---- attributes ----

fn attribute_table(tag: &str) -> Option<&'static str> {
    ATTRIBUTES
        .lines()
        .find_map(|line| line.split_once('|').filter(|(name, _)| *name == tag))
        .map(|(_, attributes)| attributes)
}

fn attributes(text: &str, offset: usize, tag: &str, present: &[String]) -> Vec<Suggestion> {
    let head = &text[..offset];
    let start = word_start(head, offset);
    // A name that is begun right after a character that is no space is not a new attribute.
    if head[..start].ends_with(['"', '\'', '=']) {
        return Vec::new();
    }
    let valued = next_char(text, offset) == Some('=');
    let mut found = Vec::new();
    let mut add = |names: &str, group: u8| {
        for name in words(names) {
            if present.iter().any(|present| present == name) {
                continue;
            }
            let mut suggestion = Suggestion::new(name, Kind::Attribute, start..offset, group);
            let boolean = words(BOOLEAN_ATTRIBUTES).any(|boolean| boolean == name);
            if !boolean && !valued {
                suggestion = suggestion.insert(format!("{name}=\"$1\""), true);
            }
            found.push(suggestion);
        }
    };
    if let Some(own) = attribute_table(tag) {
        add(own, 0);
    }
    add(GLOBAL_ATTRIBUTES, 1);
    add(ARIA_ATTRIBUTES, 2);
    add(EVENT_ATTRIBUTES, 3);
    found
}

// ---- values of attributes ----

/// The attributes whose value is the id of an element.
const ID_REFERENCES: &[&str] = &[
    "for",
    "form",
    "list",
    "headers",
    "popovertarget",
    "aria-controls",
    "aria-describedby",
    "aria-details",
    "aria-errormessage",
    "aria-flowto",
    "aria-labelledby",
    "aria-owns",
    "aria-activedescendant",
];

fn value_words(tag: &str, name: &str) -> Option<&'static str> {
    let own = format!("{tag}.{name}");
    let find = |key: &str| {
        VALUES
            .lines()
            .find_map(|line| line.split_once('|').filter(|(entry, _)| *entry == key))
            .map(|(_, values)| values)
    };
    find(&own).or_else(|| find(name))
}

fn value(
    text: &str,
    offset: usize,
    trigger: Option<char>,
    tag: &str,
    name: &str,
    start: usize,
) -> Vec<Suggestion> {
    let head = &text[..offset];
    let inner = &head[start..];
    if name == "style" {
        return inline_style(text, offset, trigger, start);
    }
    if name.starts_with("on") {
        return Vec::new();
    }
    // The token that is being written: a value is a list of words for some attributes, and one
    // word that may have a `/` or a `:` in it for others.
    let token = inner
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(start, |(at, c)| start + at + c.len_utf8());
    let range = token..offset;
    let wanted = &head[token..];
    let mut found = Vec::new();
    if name == "class" {
        for class in classes(text, token, offset) {
            found.push(Suggestion::new(class, Kind::Value, range.clone(), 0));
        }
    } else if ID_REFERENCES.contains(&name) {
        for id in ids(text, token, offset) {
            found.push(Suggestion::new(id, Kind::Value, range.clone(), 0));
        }
    }
    if let Some(table) = value_words(tag, name) {
        for word in words(table) {
            found.push(Suggestion::new(word, Kind::Value, range.clone(), 1));
        }
    }
    // Typing a character that no value starts with opens nothing.
    if trigger.is_some_and(|c| !(c.is_alphanumeric() || matches!(c, '-' | '_')))
        && wanted.is_empty()
    {
        return Vec::new();
    }
    found
}

fn inline_style(text: &str, offset: usize, trigger: Option<char>, start: usize) -> Vec<Suggestion> {
    let wrapped = format!("a{{{}", &text[start..offset]);
    let mut found = css::complete(Dialect::Css, &wrapped, wrapped.len(), trigger);
    for suggestion in &mut found {
        suggestion.replace =
            suggestion.replace.start + start - 2..suggestion.replace.end + start - 2;
    }
    found
}

fn without_word(text: &str, from: usize, to: usize) -> String {
    format!("{}{}", &text[..from], &text[to..])
}

/// The classes the page uses: those written in `class` attributes and those its style elements
/// have selectors for. The word at the cursor is left out.
fn classes(text: &str, from: usize, to: usize) -> BTreeSet<String> {
    static PATTERNS: OnceLock<(Regex, Regex, Regex)> = OnceLock::new();
    let (attribute, style, selector) = PATTERNS.get_or_init(|| {
        (
            Regex::new(r#"(?i)\bclass\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("a fixed pattern"),
            Regex::new(r"(?is)<style[^>]*>(.*?)</style>").expect("a fixed pattern"),
            Regex::new(r"(?:^|[^\w.-])\.([A-Za-z_][\w-]*)").expect("a fixed pattern"),
        )
    });
    let rest = without_word(text, from, to);
    let mut found = BTreeSet::new();
    for caps in attribute.captures_iter(&rest) {
        let list = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map_or("", |m| m.as_str());
        found.extend(list.split_whitespace().map(str::to_owned));
    }
    for caps in style.captures_iter(&rest) {
        for class in selector.captures_iter(&caps[1]) {
            found.insert(class[1].to_owned());
        }
    }
    found
}

/// The ids the page gives its elements.
fn ids(text: &str, from: usize, to: usize) -> BTreeSet<String> {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    let pattern = PATTERN.get_or_init(|| {
        Regex::new(r#"(?i)\bid\s*=\s*(?:"([^"]+)"|'([^']+)')"#).expect("a fixed pattern")
    });
    let rest = without_word(text, from, to);
    pattern
        .captures_iter(&rest)
        .filter_map(|caps| caps.get(1).or_else(|| caps.get(2)))
        .map(|m| m.as_str().to_owned())
        .collect()
}
