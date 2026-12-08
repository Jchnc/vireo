//! What the text before the cursor offers: the abbreviation that ends there, if it is one worth
//! expanding, in the language and at the place of the cursor.
//!
//! Three ways of asking differ in how sure the abbreviation has to be:
//!
//! - [`Ask::Menu`] is for the list of completions, which opens as one types and must not
//!   fill with Emmet what is only a word. A bare name is offered only when it stands for more
//!   than it says (`bq`, `a:link`, `lorem`); anything else needs an operator in it (`ul>li`,
//!   `.box`, `li*3`), or for a stylesheet, a value (`m10`, `bgc#fff`) or a name of its own
//!   (`dib`).
//! - [`Ask::Tab`] is for Tab, which has been pressed on purpose but may also be meant as a tab:
//!   a bare name expands when it is the name of an element (or stands for more, or is a custom
//!   element with a hyphen), so `ul` becomes a list and `hello` stays a word.
//! - [`Ask::Command`] is for a command that was chosen: any abbreviation that expands.

use std::ops::Range;

use vireo_language::web::{Dialect, Flavor, Scope, markup_scope, stylesheet_scope};

use crate::error::Error;
use crate::markup::{self, Word};
use crate::output::Output;
use crate::{Syntax, expand, extract};

/// How Emmet is set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// Whether abbreviations are offered and expanded at all.
    pub enabled: bool,
    /// Whether Tab expands the abbreviation before the cursor.
    pub trigger_on_tab: bool,
    /// Languages that are read as a syntax besides the ones that are known, by the name of the
    /// language in any case.
    pub languages: Vec<(String, Syntax)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_on_tab: true,
            languages: Vec::new(),
        }
    }
}

/// How sure an abbreviation has to be to be offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// For the list of completions.
    Menu,
    /// For the Tab key.
    Tab,
    /// For a command.
    Command,
}

/// An abbreviation before the cursor, and what it expands to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    /// The abbreviation as it is written.
    pub abbreviation: String,
    /// Where it is in the text, ending at the cursor.
    pub range: Range<usize>,
    /// The syntax it was read in.
    pub syntax: Syntax,
    /// What it expands to.
    pub output: Output,
}

/// How a language is read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Markup(Flavor),
    Jsx,
    Stylesheet(Dialect),
}

impl Family {
    fn of_syntax(syntax: Syntax) -> Self {
        match syntax {
            Syntax::Html => Self::Markup(Flavor::Html),
            Syntax::Xml => Self::Markup(Flavor::Xml),
            Syntax::Jsx => Self::Jsx,
            Syntax::Css => Self::Stylesheet(Dialect::Css),
            Syntax::Scss => Self::Stylesheet(Dialect::Scss),
            Syntax::Sass => Self::Stylesheet(Dialect::Sass),
            Syntax::Less => Self::Stylesheet(Dialect::Less),
        }
    }
}

/// The syntax of the language called `language`, from the names of the registry and from what
/// the settings add.
pub fn syntax_of(config: &Config, language: &str) -> Option<Syntax> {
    if let Some((_, syntax)) = config
        .languages
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(language))
    {
        return Some(*syntax);
    }
    match language {
        "HTML" | "Vue" | "Svelte" => Some(Syntax::Html),
        "XML" => Some(Syntax::Xml),
        "JavaScript" | "TSX" => Some(Syntax::Jsx),
        "CSS" => Some(Syntax::Css),
        "SCSS" => Some(Syntax::Scss),
        "Sass" => Some(Syntax::Sass),
        "Less" => Some(Syntax::Less),
        _ => None,
    }
}

/// The abbreviation that ends at `offset` of `text`, a document of `language`, if it is one to
/// be offered when `ask`ed that way, and what it expands to.
pub fn propose(
    config: &Config,
    language: &str,
    text: &str,
    offset: usize,
    ask: Ask,
) -> Option<Proposal> {
    if !config.enabled || (ask == Ask::Tab && !config.trigger_on_tab) {
        return None;
    }
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let (syntax, statement) = place(
        Family::of_syntax(syntax_of(config, language)?),
        text,
        offset,
    )?;
    let line = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let abbreviation = extract(syntax, &text[line..offset])?;
    let start = offset - abbreviation.len();
    if statement.is_some_and(|statement| !text[statement.min(start)..start].trim().is_empty()) {
        return None;
    }
    if !fits(syntax, abbreviation, &text[..start], ask) {
        return None;
    }
    let output = expand(syntax, abbreviation).ok()?;
    if ask == Ask::Menu && !syntax.is_markup() && output.stops() > 0 {
        // A property with no value yet is the completion's to offer.
        return None;
    }
    Some(Proposal {
        abbreviation: abbreviation.to_owned(),
        range: start..offset,
        syntax,
        output,
    })
}

/// The syntax that is written at `offset` of `text`, and where the statement starts when it is a
/// stylesheet; `None` where nothing is written.
fn place(family: Family, text: &str, offset: usize) -> Option<(Syntax, Option<usize>)> {
    let scope = match family {
        Family::Markup(flavor) => markup_scope(flavor, text, offset)?,
        Family::Jsx => Scope::Markup,
        Family::Stylesheet(dialect) => stylesheet_scope(dialect, text, offset)?,
    };
    Some(match scope {
        Scope::Markup => (
            match family {
                Family::Markup(Flavor::Xml) => Syntax::Xml,
                Family::Jsx => Syntax::Jsx,
                _ => Syntax::Html,
            },
            None,
        ),
        Scope::Declaration { dialect, statement } => (
            match dialect {
                Dialect::Scss => Syntax::Scss,
                Dialect::Sass => Syntax::Sass,
                Dialect::Less => Syntax::Less,
                _ => Syntax::Css,
            },
            Some(statement),
        ),
    })
}

/// The characters that are operators of an abbreviation of markup.
const OPERATORS: [char; 13] = [
    '>', '+', '^', '*', '#', '.', '[', ']', '{', '}', '(', ')', '$',
];

/// The operators that make a tree of elements.
const TREE: [char; 5] = ['>', '+', '^', '*', '('];

/// Whether the abbreviation is one to offer when asked as `ask`, from what it is and what is
/// before it.
fn fits(syntax: Syntax, abbreviation: &str, before: &str, ask: Ask) -> bool {
    if ask == Ask::Command {
        return true;
    }
    if !syntax.is_markup() {
        return stylesheet_fits(abbreviation, ask);
    }
    if syntax == Syntax::Jsx && !jsx_position(before) {
        return false;
    }
    if markup::is_page(abbreviation) {
        // A page is the start of a document, and nowhere else.
        return before.trim().is_empty() || ask == Ask::Tab && syntax == Syntax::Html;
    }
    let compound = abbreviation.contains(OPERATORS) || abbreviation.contains('@');
    if !compound {
        return match (markup::word(abbreviation), ask) {
            (Word::Alias, _) => true,
            (Word::Element | Word::Custom, Ask::Tab) => syntax != Syntax::Xml,
            _ => false,
        };
    }
    // A tree of elements, which XML has no other way to tell from text.
    let tree = abbreviation.contains(TREE);
    if ask == Ask::Tab {
        return syntax != Syntax::Xml || tree;
    }
    if syntax == Syntax::Xml {
        return tree;
    }
    let name_end = abbreviation
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':')))
        .unwrap_or(abbreviation.len());
    let name = &abbreviation[..name_end];
    // What does not start with an element or an alias is more likely to be prose, like a file
    // name, or code.
    let known = name.is_empty()
        || matches!(
            markup::word(name),
            Word::Element | Word::Alias | Word::Custom
        )
        || name.starts_with(char::is_uppercase) && syntax == Syntax::Jsx;
    if syntax == Syntax::Jsx {
        // Code has dots and braces too.
        return known && (tree || name.is_empty() || abbreviation.contains(['[', '{']));
    }
    known
}

/// Whether an abbreviation of a stylesheet is one to offer: it has a value, or is a name of its
/// own, and is not the name of an element as a nested rule would be.
fn stylesheet_fits(abbreviation: &str, ask: Ask) -> bool {
    if ask == Ask::Tab {
        return true;
    }
    let lead_end = abbreviation
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(abbreviation.len());
    !markup::is_element(&abbreviation[..lead_end])
}

/// Whether the text `before` an abbreviation of JSX leaves it where an element may be: at the
/// start of a line, or after what is followed by an expression, and not inside a string or
/// after a comment began.
fn jsx_position(before: &str) -> bool {
    let line = before.rfind('\n').map_or(before, |at| &before[at + 1..]);
    let quotes = |quote: char| line.matches(quote).count() % 2 == 1;
    if line.contains("//") || quotes('"') || quotes('\'') || quotes('`') {
        return false;
    }
    let line = line.trim_end();
    if line.is_empty() {
        return true;
    }
    ["(", "=>", "?", ":", "&&", "||", ">", "return"]
        .iter()
        .any(|lead| {
            line.ends_with(lead)
                && (*lead != "return" || {
                    let head = &line[..line.len() - lead.len()];
                    !head.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$')
                })
        })
}

/// The expansion of `abbreviation` that wraps `text`, in `syntax`.
pub fn wrap(syntax: Syntax, abbreviation: &str, text: &str) -> Result<Output, Error> {
    if syntax.is_markup() {
        markup::expand(syntax, abbreviation, Some(text))
    } else {
        Err(Error::Empty)
    }
}

#[cfg(test)]
mod tests;
