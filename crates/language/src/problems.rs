//! Telling the application what a language it asked for could not load, so that it can show a
//! person who is not developing the extension what is wrong with it.

use std::{path::PathBuf, sync::OnceLock};

use crate::{query::QueryCompileError, spec::QueryKind, wasm::GrammarError};

/// What failed to load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    /// The grammar: the file is missing, is not a tree-sitter grammar or was built by a CLI that
    /// Vireo does not read.
    Grammar,
    /// A query that does not compile against the grammar.
    Query(QueryKind),
}

/// A grammar or a query that could not be loaded, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadProblem {
    /// Display name of the language.
    pub language: String,
    /// What failed.
    pub kind: ProblemKind,
    /// The file, which is how the extension it belongs to is found.
    pub file: PathBuf,
    /// Line of the mistake in that file, counted from 1.
    pub line: Option<usize>,
    /// Column of the mistake, counted from 1.
    pub column: Option<usize>,
    /// What is wrong, in a line.
    pub message: String,
}

type Sink = Box<dyn Fn(LoadProblem) + Send + Sync>;

static SINK: OnceLock<Sink> = OnceLock::new();

/// Sets what is told about every problem of a language that has files: the grammars and queries
/// of extensions, which are the ones a person can fix. Each is told once for the value of the
/// language it was found for, from the thread that loaded it. Only the first sink is kept;
/// whether this one was.
pub fn set_problem_sink(sink: impl Fn(LoadProblem) + Send + Sync + 'static) -> bool {
    SINK.set(Box::new(sink)).is_ok()
}

fn tell(problem: LoadProblem) {
    if let Some(sink) = SINK.get() {
        sink(problem);
    }
}

pub(crate) fn grammar_failed(language: &str, error: &GrammarError) {
    if error.path.as_os_str().is_empty() {
        return;
    }
    tell(LoadProblem {
        language: language.to_owned(),
        kind: ProblemKind::Grammar,
        file: error.path.clone(),
        line: None,
        column: None,
        message: error.reason.clone(),
    });
}

pub(crate) fn query_failed(error: &QueryCompileError) {
    let Some(file) = error.file.clone() else {
        return;
    };
    tell(LoadProblem {
        language: error.language.clone(),
        kind: ProblemKind::Query(error.kind),
        file,
        line: error.line,
        column: error.column,
        message: error.message.clone(),
    });
}
