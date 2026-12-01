//! A language and its lazily loaded grammar and queries.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::SystemTime,
};

use regex::Regex;
use thiserror::Error;
use vireo_editor_core::Typing;

use crate::{
    problems,
    query::{
        self, Compile, FoldQuery, HighlightQuery, IndentQuery, InjectionQuery, OutlineQuery,
        QueryCompileError,
    },
    registry,
    spec::{Grammar, LanguageSpec, Queries, QueryKind},
    wasm::{self, GrammarError},
};

/// Name of the language of `.env` files.
pub(crate) const DOTENV: &str = "Dotenv";

/// What can go wrong when a language is made ready to use.
#[derive(Debug, Clone, Error)]
pub enum LanguageError {
    /// The grammar could not be loaded.
    #[error("{0}")]
    Grammar(#[from] GrammarError),
    /// One of the queries does not compile against the grammar.
    #[error("{0}")]
    Query(#[from] QueryCompileError),
}

type Lazy<T> = OnceLock<Result<Option<T>, QueryCompileError>>;

/// What a file looked like when it was looked at: its size and the time it was last
/// written, or `None` when it could not be read.
type Stamp = Option<(u64, Option<SystemTime>)>;

fn stamp(path: &Path) -> Stamp {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// A language the editor can parse and highlight.
///
/// Obtained from a [`crate::LanguageRegistry`]. A grammar built into Vireo is
/// available immediately; one built to WebAssembly is compiled, and every
/// query is read and compiled, on first use, so callers that know which
/// language a file needs should [`warm_up`](Language::warm_up) off the UI
/// thread.
pub struct Language {
    spec: LanguageSpec,
    /// The files the language is made of, as they were when it was made.
    stamps: Vec<(PathBuf, Stamp)>,
    first_line: Option<Regex>,
    grammar: OnceLock<Result<tree_sitter::Language, GrammarError>>,
    highlights: Lazy<HighlightQuery>,
    injections: Lazy<InjectionQuery>,
    folds: Lazy<FoldQuery>,
    indents: Lazy<IndentQuery>,
    outline: Lazy<OutlineQuery>,
}

impl Language {
    pub(crate) fn new(spec: LanguageSpec) -> Self {
        let first_line = spec.first_line.as_deref().and_then(|pattern| {
            Regex::new(pattern)
                .inspect_err(|error| {
                    tracing::warn!(language = %spec.name, %error, "invalid first-line pattern");
                })
                .ok()
        });
        let stamps = files_of(&spec)
            .into_iter()
            .map(|path| {
                let stamp = stamp(&path);
                (path, stamp)
            })
            .collect();
        Self {
            spec,
            stamps,
            first_line,
            grammar: OnceLock::new(),
            highlights: OnceLock::new(),
            injections: OnceLock::new(),
            folds: OnceLock::new(),
            indents: OnceLock::new(),
            outline: OnceLock::new(),
        }
    }

    /// Display name, such as `"Rust"` or `"TypeScript"`.
    pub fn name(&self) -> &str {
        &self.spec.name
    }

    /// What the language is made of.
    pub fn spec(&self) -> &LanguageSpec {
        &self.spec
    }

    /// Prefix that comments out a line, including the separating space.
    pub fn line_comment(&self) -> Option<&str> {
        self.spec.line_comment.as_deref()
    }

    /// Opening and closing delimiters of a block comment.
    pub fn block_comment(&self) -> Option<(&str, &str)> {
        self.spec
            .block_comment
            .as_ref()
            .map(|(open, close)| (open.as_ref(), close.as_ref()))
    }

    /// How typing behaves in this language, when it differs from the default.
    pub fn typing(&self) -> Option<&Typing> {
        self.spec.typing.as_ref()
    }

    /// Whether files of this language are `KEY=value` lists whose values are
    /// secrets, which [`crate::secrets`] finds so an editor can hide them.
    pub fn holds_secrets(&self) -> bool {
        self.spec.name == DOTENV
    }

    /// Whether the language has a grammar, and so a syntax tree. One that has
    /// none is only named: it gets comments toggled and tools attached, not colors.
    pub fn has_grammar(&self) -> bool {
        self.spec.grammar.is_some()
    }

    /// Whether the language has a query that selects folds.
    pub fn has_folds(&self) -> bool {
        !self.spec.queries.folds.is_empty()
    }

    /// Whether the language has a query that selects outline items.
    pub fn has_outline(&self) -> bool {
        !self.spec.queries.outline.is_empty()
    }

    /// Whether the language has a query that says how deep lines are indented.
    pub fn has_indents(&self) -> bool {
        !self.spec.queries.indents.is_empty()
    }

    /// The files the language is defined by that may change on disk: its
    /// grammar and its queries.
    pub fn files(&self) -> Vec<PathBuf> {
        files_of(&self.spec)
    }

    /// Whether a language made from `spec` now would be this one: the description
    /// is the same and so are the files it is made of.
    pub(crate) fn is_current(&self, spec: &LanguageSpec) -> bool {
        self.spec == *spec && self.stamps.iter().all(|(path, was)| stamp(path) == *was)
    }

    /// Whether the first line of a file shows it is of this language.
    pub(crate) fn matches_first_line(&self, line: &str) -> bool {
        self.first_line.as_ref().is_some_and(|re| re.is_match(line))
    }

    /// Loads the grammar and compiles the queries now instead of on first use.
    ///
    /// A WebAssembly grammar takes tens of milliseconds to compile and each
    /// query a few, so callers that know which language a file needs do this
    /// off the UI thread. Every query is tried; the first error is returned.
    pub fn warm_up(&self) -> Result<(), LanguageError> {
        if !self.has_grammar() {
            return Ok(());
        }
        self.grammar_result().as_ref().map_err(Clone::clone)?;
        let mut first: Option<QueryCompileError> = None;
        let mut keep = |found: Result<(), QueryCompileError>| {
            if let Err(error) = found {
                first.get_or_insert(error);
            }
        };
        keep(self.highlight_query().map(drop));
        keep(self.injection_query().map(drop));
        keep(self.fold_query().map(drop));
        keep(self.indent_query().map(drop));
        keep(self.outline_query().map(drop));
        first.map_or(Ok(()), |error| Err(error.into()))
    }

    pub(crate) fn same_language(&self, other: &Language) -> bool {
        std::ptr::eq(self, other)
    }

    /// Finds the language an injection names.
    pub(crate) fn resolve_injection(name: &str) -> Option<Arc<Language>> {
        registry::global().by_name(name)
    }

    fn grammar_result(&self) -> &Result<tree_sitter::Language, GrammarError> {
        self.grammar.get_or_init(|| {
            let loaded = match &self.spec.grammar {
                Some(Grammar::Native(grammar)) => Ok(grammar()),
                Some(Grammar::Wasm { path, symbol }) => wasm::load(path, symbol.as_deref()),
                None => Err(GrammarError {
                    path: PathBuf::new(),
                    reason: "the language has no grammar".to_owned(),
                }),
            };
            loaded.inspect_err(|error| {
                tracing::error!(language = %self.spec.name, %error, "grammar does not load");
                problems::grammar_failed(&self.spec.name, error);
            })
        })
    }

    /// The grammar, once it loaded; loading it if it has not been.
    pub(crate) fn grammar(&self) -> Option<&tree_sitter::Language> {
        self.grammar_result().as_ref().ok()
    }

    /// Whether the grammar runs in the WebAssembly runtime.
    pub(crate) fn is_wasm(&self) -> bool {
        matches!(self.spec.grammar, Some(Grammar::Wasm { .. }))
    }

    pub(crate) fn highlight_query(&self) -> Result<Option<&HighlightQuery>, QueryCompileError> {
        self.query(
            &self.highlights,
            QueryKind::Highlights,
            query::compile_highlights,
        )
    }

    pub(crate) fn injection_query(&self) -> Result<Option<&InjectionQuery>, QueryCompileError> {
        self.query(
            &self.injections,
            QueryKind::Injections,
            query::compile_injections,
        )
    }

    pub(crate) fn fold_query(&self) -> Result<Option<&FoldQuery>, QueryCompileError> {
        self.query(&self.folds, QueryKind::Folds, query::compile_folds)
    }

    pub(crate) fn indent_query(&self) -> Result<Option<&IndentQuery>, QueryCompileError> {
        self.query(&self.indents, QueryKind::Indents, query::compile_indents)
    }

    pub(crate) fn outline_query(&self) -> Result<Option<&OutlineQuery>, QueryCompileError> {
        self.query(&self.outline, QueryKind::Outline, query::compile_outline)
    }

    /// The compiled query kept in `cell`, compiling it the first time it is asked for.
    fn query<'a, T>(
        &'a self,
        cell: &'a Lazy<T>,
        kind: QueryKind,
        compile: Compile<T>,
    ) -> Result<Option<&'a T>, QueryCompileError> {
        cell.get_or_init(|| {
            let sources = self.spec.queries.of(kind);
            if sources.is_empty() {
                return Ok(None);
            }
            // A grammar that failed to load was reported when it did.
            let Some(grammar) = self.grammar() else {
                return Ok(None);
            };
            compile(grammar, &self.spec.name, sources).inspect_err(|error| {
                tracing::error!(%error, "query does not compile; what it drives stays off");
                problems::query_failed(error);
            })
        })
        .as_ref()
        .map(Option::as_ref)
        .map_err(Clone::clone)
    }

    /// The queries of the language.
    pub fn queries(&self) -> &Queries {
        &self.spec.queries
    }
}

/// The files `spec` reads: its grammar and its queries.
fn files_of(spec: &LanguageSpec) -> Vec<PathBuf> {
    let grammar = match &spec.grammar {
        Some(Grammar::Wasm { path, .. }) => Some(path.clone()),
        _ => None,
    };
    let queries = QueryKind::ALL
        .into_iter()
        .flat_map(|kind| spec.queries.of(kind))
        .filter_map(|source| source.file().map(Path::to_path_buf));
    grammar.into_iter().chain(queries).collect()
}
