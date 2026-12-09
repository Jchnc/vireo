//! Why an abbreviation does not expand.

use std::fmt;

/// What is wrong with an abbreviation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is nothing to expand.
    Empty,
    /// A character that cannot be here, at this byte of the abbreviation.
    Unexpected {
        /// Where it stands.
        at: usize,
        /// What it is.
        found: char,
    },
    /// The abbreviation ends where more is needed, such as after `>`.
    Incomplete,
    /// A bracket, a brace, a parenthesis or a quote that is opened and not closed.
    Unclosed(char),
    /// A repeat that is no number, or that asks for more than is written.
    Repeat,
    /// What the abbreviation writes is too much to be what was meant.
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("nothing to expand"),
            Self::Unexpected { at, found } => write!(f, "unexpected `{found}` at {at}"),
            Self::Incomplete => f.write_str("the abbreviation is not finished"),
            Self::Unclosed(open) => write!(f, "`{open}` is never closed"),
            Self::Repeat => f.write_str("not a number to repeat by"),
            Self::TooLarge => f.write_str("the expansion would be too large"),
        }
    }
}

impl std::error::Error for Error {}
