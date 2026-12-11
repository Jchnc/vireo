//! Abbreviations of markup: HTML, XML and JSX.

mod document;
mod lorem;
mod parse;
mod render;
mod resolve;
mod snippets;
mod tags;
mod tree;

use crate::Syntax;
use crate::error::Error;
use crate::output::Output;

/// What a word of an abbreviation is, to tell it from prose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    /// The name of an element of HTML.
    Element,
    /// A name that stands for more than it says, such as `bq`, `a:link` or `lorem`.
    Alias,
    /// A name with a hyphen, which is how the name of a custom element is written.
    Custom,
    /// Anything else.
    Other,
}

/// What `word`, an abbreviation that is only a name, is.
pub(crate) fn word(word: &str) -> Word {
    if is_element(word) {
        Word::Element
    } else if snippets::lookup(word).is_some()
        || word == "lorem"
        || word
            .strip_prefix("lorem")
            .is_some_and(|count| count.parse::<u32>().is_ok())
    {
        Word::Alias
    } else if word.contains('-') {
        Word::Custom
    } else {
        Word::Other
    }
}

/// Whether `name` is the name of an element of HTML.
pub(crate) fn is_element(name: &str) -> bool {
    tags::is_element(name)
}

/// Whether `abbreviation` is the whole of a page: `!` and the names that start with `html:`.
pub(crate) fn is_page(abbreviation: &str) -> bool {
    document::page(abbreviation).is_some()
}

/// The most text an expansion may have.
const MAX_LENGTH: usize = 200_000;

/// Expands `abbreviation`, wrapping `wrapped` when there is text to wrap.
pub(crate) fn expand(
    syntax: Syntax,
    abbreviation: &str,
    wrapped: Option<&str>,
) -> Result<Output, Error> {
    if abbreviation.len() > crate::LONGEST_ABBREVIATION {
        return Err(Error::TooLarge);
    }
    if wrapped.is_none()
        && syntax == Syntax::Html
        && let Some(page) = document::page(abbreviation)
    {
        return Ok(page);
    }
    let nodes = parse::parse(abbreviation)?;
    let lines = wrapped.map(lines_of);
    let items = resolve::Resolver::new(syntax, lines.as_deref()).resolve(&nodes)?;
    let output = render::render(&items, syntax);
    if output.plain().len() > MAX_LENGTH {
        return Err(Error::TooLarge);
    }
    Ok(output)
}

/// The lines of the text that is wrapped, without the indentation they all have, and without
/// empty lines at the ends.
fn lines_of(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let first = lines.iter().position(|line| !line.trim().is_empty());
    let last = lines.iter().rposition(|line| !line.trim().is_empty());
    let (Some(first), Some(last)) = (first, last) else {
        return Vec::new();
    };
    let lines = &lines[first..=last];
    let shared = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.get(shared..).unwrap_or("").trim_end().to_owned())
        .collect()
}

#[cfg(test)]
mod tests;
