//! Emmet: abbreviations that expand to markup and to the declarations of stylesheets, and
//! the matching of tags in a document.
//!
//! [`expand`] turns an abbreviation such as `ul>li.item$*3` into an [`Output`]: text with the
//! places to type in it, which the editor inserts as a snippet. [`extract`] finds the
//! abbreviation that ends at the cursor. Both read nothing but their arguments.

#![warn(missing_docs)]

mod error;
mod extract;
mod markup;
mod output;
mod pairs;
mod stylesheet;
mod suggest;

pub use error::Error;
pub use extract::extract;
pub use output::{Output, Piece};
pub use pairs::{
    Element, Replacement, balance_inward, balance_outward, elements, matching_pair, remove_tag,
};
pub use suggest::{Ask, Config, Proposal, propose, syntax_of, wrap};

/// The longest abbreviation that is read, far above any a person writes. What is longer is no
/// abbreviation, and reading it would cost more than it gives: its depth is the depth of the
/// recursion that reads it, and a run of `$` is as wide as it is long.
pub(crate) const LONGEST_ABBREVIATION: usize = 2048;

/// What an abbreviation expands to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Syntax {
    /// HTML: void elements have no closing tag, and boolean attributes no value.
    Html,
    /// XML: an element with no content closes itself.
    Xml,
    /// JSX: `className` and `htmlFor`, and elements that close themselves with ` />`.
    Jsx,
    /// CSS.
    Css,
    /// SCSS.
    Scss,
    /// Sass, in the indented syntax, which has no semicolons.
    Sass,
    /// Less.
    Less,
}

impl Syntax {
    /// Whether the syntax is one of markup.
    pub fn is_markup(self) -> bool {
        matches!(self, Self::Html | Self::Xml | Self::Jsx)
    }

    /// The name of the syntax, as the settings write it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Xml => "xml",
            Self::Jsx => "jsx",
            Self::Css => "css",
            Self::Scss => "scss",
            Self::Sass => "sass",
            Self::Less => "less",
        }
    }

    /// The syntax that `name` names, in any case.
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::Html,
            Self::Xml,
            Self::Jsx,
            Self::Css,
            Self::Scss,
            Self::Sass,
            Self::Less,
        ]
        .into_iter()
        .find(|syntax| syntax.name().eq_ignore_ascii_case(name.trim()))
    }
}

/// Expands `abbreviation` in `syntax`.
pub fn expand(syntax: Syntax, abbreviation: &str) -> Result<Output, Error> {
    if syntax.is_markup() {
        markup::expand(syntax, abbreviation, None)
    } else {
        stylesheet::expand(syntax, abbreviation)
    }
}
