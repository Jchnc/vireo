use thiserror::Error;

/// Why a file was not formatted.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Error {
    /// The text is not valid in its language, so formatting could change what it means.
    #[error("syntax error at line {line}, column {column}: {message}")]
    Syntax {
        /// Line of the error, from 1.
        line: usize,
        /// Column of the error, from 1.
        column: usize,
        /// What is wrong there.
        message: String,
    },
    /// The text is longer than the formatters take.
    #[error("too large to format")]
    TooLarge,
    /// The text nests deeper than the formatter follows.
    #[error("nested too deeply to format")]
    TooDeep,
    /// The result did not hold what the text held, so it was dropped. This is a bug of the
    /// formatter, never of the file.
    #[error("the formatter's result was not safe to use: {0}")]
    Unsafe(String),
    /// The program of a project's own formatter failed or could not run.
    #[error("{0}")]
    External(String),
}

impl Error {
    /// A syntax error at byte `offset` of `text`.
    pub(crate) fn syntax_at(text: &str, offset: usize, message: impl Into<String>) -> Self {
        let before = &text[..text.floor_char_boundary(offset)];
        let line = before.matches('\n').count() + 1;
        let start = before.rfind('\n').map_or(0, |at| at + 1);
        Self::Syntax {
            line,
            column: before[start..].chars().count() + 1,
            message: message.into(),
        }
    }
}
