//! A JSON formatter that keeps comments.
//!
//! The text is read into a small tree whose lists hold their items and their comments in the
//! order they were written, then written again. A list stays on one line when it fits, when
//! it has no comment and when its author did not spread it: an array of values is gathered
//! when it fits, an object stays open when it was open, and a list that holds other lists
//! stays open unless it was written on one line. Numbers wrap like text, many to a line.
//! Blank lines between items stay, one at most. Trailing commas follow
//! [`TrailingCommas`] in files with comments.

mod lex;
mod parse;
mod print;

use crate::{Error, Options};

pub use parse::to_value;

/// How deep lists may nest.
const MAX_DEPTH: usize = 200;

/// Formats `text`; trailing commas are only written when `commas` allows them, which
/// JSON with comments does.
pub fn format(text: &str, commas: bool, options: &Options) -> Result<String, Error> {
    let tokens = lex::lex(text)?;
    let document = parse::parse(text, &tokens)?;
    let formatted = print::print(text, &document, commas, options);
    check(text, &tokens, &formatted)?;
    Ok(formatted)
}

/// Fails when `formatted` does not hold what `text` held: the same strings and numbers in the
/// same order and the same comments, which may have moved.
fn check(text: &str, tokens: &[lex::Token], formatted: &str) -> Result<(), Error> {
    let again = lex::lex(formatted)
        .map_err(|err| Error::Unsafe(format!("the result does not parse: {err}")))?;
    let signature = |text: &str, tokens: &[lex::Token]| -> (Vec<String>, Vec<String>) {
        let (comments, values): (Vec<_>, Vec<_>) = tokens
            .iter()
            .filter(|token| token.kind != lex::Kind::Comma)
            .partition(|token| token.kind.is_comment());
        let words = |tokens: Vec<&lex::Token>| {
            tokens
                .into_iter()
                .map(|token| {
                    text[token.start..token.end]
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
        };
        let mut comments = words(comments);
        comments.sort_unstable();
        (words(values), comments)
    };
    if signature(text, tokens) == signature(formatted, &again) {
        Ok(())
    } else {
        Err(Error::Unsafe("its content differs".to_owned()))
    }
}

#[cfg(test)]
mod tests;
