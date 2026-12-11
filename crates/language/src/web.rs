//! Completion for the languages of the web that needs no language server: what a stylesheet
//! or a page offers at the cursor, read from the text and from tables the code carries.
//!
//! [`complete`] takes the whole text and the cursor, and gives back the suggestions with the
//! range each replaces. It reads what stands before the cursor to tell where it is (a property
//! name, a value, a selector, an at-rule, a tag, an attribute), and the whole text for the
//! names that the document defines itself: custom properties, the variables and mixins of
//! SCSS, Sass and Less, the classes of a page. A language server that answers as well has the
//! last word on what is the same: the caller drops the suggestions whose labels it also got.

mod color;
mod css;
mod css_data;
mod css_docs;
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

pub use color::color_of;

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
    /// What the details panel says, in Markdown, when it has more to tell than the label.
    pub documentation: Option<String>,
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
            documentation: None,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    fn documented(mut self, documentation: Option<String>) -> Self {
        self.documentation = documentation;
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

/// How markup is read, to tell where it may be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flavor {
    /// HTML, and the templates of pages: `<style>` holds a stylesheet and `<script>` holds none.
    Html,
    /// XML, which has no stylesheets in it.
    Xml,
}

/// Where in a document an abbreviation may be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Among the elements of a document.
    Markup,
    /// Where a declaration may start: `statement` is the byte where the statement under the
    /// cursor begins.
    Declaration {
        /// The language of the stylesheet.
        dialect: Dialect,
        /// Where the statement begins.
        statement: usize,
    },
}

/// What may be written at `offset` of `text`, read as markup of the `flavor`: elements in the
/// text between them, and declarations in a `<style>` element. Not in a tag, in the value of an
/// attribute, in a comment, in a script or in a `<style>` outside a block of declarations.
pub fn markup_scope(flavor: Flavor, text: &str, offset: usize) -> Option<Scope> {
    let offset = floor_boundary(text, offset);
    match (flavor, html::spot(&text[..offset])) {
        (_, html::Spot::Text) => Some(Scope::Markup),
        (Flavor::Html, html::Spot::Style(start)) => {
            let scope = stylesheet_scope(Dialect::Css, &text[start..], offset - start)?;
            match scope {
                Scope::Declaration { dialect, statement } => Some(Scope::Declaration {
                    dialect,
                    statement: statement + start,
                }),
                Scope::Markup => None,
            }
        }
        _ => None,
    }
}

/// Where a declaration may be written at `offset` of `text`, a stylesheet of `dialect`.
pub fn stylesheet_scope(dialect: Dialect, text: &str, offset: usize) -> Option<Scope> {
    let offset = floor_boundary(text, offset);
    css::declaration_start(dialect, text, offset)
        .map(|statement| Scope::Declaration { dialect, statement })
}

/// The largest offset up to `offset` that `text` has a character boundary at.
fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

/// The keywords that the CSS property `name` takes, in the order its table lists them, or `None`
/// when `name` is not a property.
pub fn property_keywords(name: &str) -> Option<Vec<&'static str>> {
    css::property_keywords(name)
}

/// Whether `word` is the name of a color in CSS, such as `tomato`, `transparent` or `currentcolor`.
pub fn is_color_keyword(word: &str) -> bool {
    words(css_data::COLORS).any(|color| color == word)
}

/// Where the end tag of the element called `name`, in lowercase, starts in `text`, the text that
/// follows the start tag of an element whose content is not markup, such as `script`. The case of
/// the tag does not matter. Nothing is copied: the rest of a document would be, for each such
/// element in it.
pub fn raw_text_end(text: &str, name: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = text[from..].find("</") {
        let start = from + found;
        let after = &text.as_bytes()[start + 2..];
        if after.len() >= name.len() && after[..name.len()].eq_ignore_ascii_case(name.as_bytes()) {
            return Some(start);
        }
        from = start + 2;
    }
    None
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
