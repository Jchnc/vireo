//! Completion for the languages of the web that needs no language server: what a stylesheet
//! or a page offers at the cursor, read from the text and from tables the code carries.
//!
//! [`complete`] takes the whole text and the cursor, and gives back the suggestions with the
//! range each replaces. It reads what stands before the cursor to tell where it is (a property
//! name, a value, a selector, an at-rule, a tag, an attribute), and the whole text for the
//! names that the document defines itself: custom properties, the variables and mixins of
//! SCSS, Sass and Less, the classes of a page. A language server that answers as well has the
//! last word on what is the same: the caller drops the suggestions whose labels it also got.

mod css;
mod css_data;
mod html;
mod html_data;

use std::ops::Range;

/// The languages [`complete`] knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// CSS.
    Css,
    /// SCSS.
    Scss,
    /// Sass, in the indented syntax.
    Sass,
    /// Less.
    Less,
    /// HTML, and the markup of a page.
    Html,
}

impl Dialect {
    /// The dialect of the language named `name` in the registry.
    pub fn of_language(name: &str) -> Option<Self> {
        match name {
            "CSS" => Some(Self::Css),
            "SCSS" => Some(Self::Scss),
            "Sass" => Some(Self::Sass),
            "Less" => Some(Self::Less),
            "HTML" => Some(Self::Html),
            _ => None,
        }
    }

    /// Whether the dialect is a stylesheet language.
    pub fn is_stylesheet(self) -> bool {
        self != Self::Html
    }
}

/// What a suggestion is, which picks its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The name of a property.
    Property,
    /// A keyword that a property takes.
    Value,
    /// A color.
    Color,
    /// A function.
    Function,
    /// An at-rule, or another word of the language.
    Keyword,
    /// A pseudo-class, a pseudo-element or another part of a selector.
    Selector,
    /// A variable or a custom property.
    Variable,
    /// A mixin or a placeholder.
    Mixin,
    /// The name of an element.
    Tag,
    /// The name of an attribute.
    Attribute,
    /// A unit of measure.
    Unit,
}

/// One thing the cursor may be completed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// What the list shows, and what is matched against what was typed.
    pub label: String,
    /// What is written instead of the label, when it is another text.
    pub insert: Option<String>,
    /// Whether `insert` is a snippet, with `$1` for the places to type in.
    pub snippet: bool,
    /// What it is.
    pub kind: Kind,
    /// A few words beside the label.
    pub detail: Option<String>,
    /// The bytes of the text that it replaces, ending at the cursor.
    pub replace: Range<usize>,
    /// The text the list is ordered by.
    pub sort: String,
}

impl Suggestion {
    fn new(label: impl Into<String>, kind: Kind, replace: Range<usize>, group: u8) -> Self {
        let label = label.into();
        Self {
            sort: format!("{group}{label}"),
            label,
            insert: None,
            snippet: false,
            kind,
            detail: None,
            replace,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn insert(mut self, insert: impl Into<String>, snippet: bool) -> Self {
        self.insert = Some(insert.into());
        self.snippet = snippet;
        self
    }
}

/// What completes the text at `offset`, a byte offset of `text`. `trigger` is the character
/// that was just typed, when the request is the answer to typing one.
pub fn complete(
    dialect: Dialect,
    text: &str,
    offset: usize,
    trigger: Option<char>,
) -> Vec<Suggestion> {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let mut found = if dialect == Dialect::Html {
        html::complete(text, offset, trigger)
    } else {
        css::complete(dialect, text, offset, trigger)
    };
    // One suggestion for each label, the first that was made.
    let mut seen = std::collections::HashSet::new();
    found.retain(|suggestion| seen.insert((suggestion.label.clone(), suggestion.kind)));
    found
}

/// The byte where the run of name characters that ends at `end` begins.
fn word_start(text: &str, end: usize) -> usize {
    let head = &text[..end];
    let trimmed = head.trim_end_matches(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
    trimmed.len()
}

/// The words of a table, separated by spaces.
fn words(table: &str) -> impl Iterator<Item = &str> {
    table.split_whitespace()
}

#[cfg(test)]
mod tests;
