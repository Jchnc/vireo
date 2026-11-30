//! The queries of a language, compiled against its grammar, and the errors
//! that come of writing them.

use std::{fmt, path::PathBuf, sync::mpsc, thread, time::Duration};

use thiserror::Error;
use tree_sitter::{Query, QueryError, QueryErrorKind};

use crate::{
    folds::FoldKind,
    highlight::{Role, role_for_capture},
    outline::OutlineKind,
    spec::{QueryKind, Source},
};

/// A query that failed to compile, with where in its file.
///
/// Bundled queries are checked by the test suite, so for those this only shows
/// up when a grammar and its query drift apart after a dependency update. For
/// an extension's queries it is the error to show the author.
#[derive(Debug, Clone, Error)]
pub struct QueryCompileError {
    /// Display name of the language.
    pub language: String,
    /// Which query it is.
    pub kind: QueryKind,
    /// The file the query was read from, when it was read from one.
    pub file: Option<PathBuf>,
    /// Line of the problem in that text, counted from 1.
    pub line: Option<usize>,
    /// Column of the problem, counted from 1.
    pub column: Option<usize>,
    /// What is wrong, in a line.
    pub message: String,
}

impl fmt::Display for QueryCompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid {} query for {}", self.kind, self.language)?;
        if let Some(file) = &self.file {
            write!(f, " ({}", file.display())?;
            if let Some(line) = self.line {
                write!(f, ":{line}")?;
                if let Some(column) = self.column {
                    write!(f, ":{column}")?;
                }
            }
            f.write_str(")")?;
        }
        write!(f, ": {}", self.message)
    }
}

impl QueryCompileError {
    pub(crate) fn new(language: &str, kind: QueryKind, source: &Source, message: String) -> Self {
        Self {
            language: language.to_owned(),
            kind,
            file: source.file().map(Into::into),
            line: None,
            column: None,
            message,
        }
    }
}

/// The message of `error` in a line: what is wrong and the token it is about,
/// without the pointer into the source that tree-sitter draws below it.
fn plain_message(error: &QueryError) -> String {
    let near = error
        .message
        .lines()
        .find(|line| !line.trim().is_empty())
        .map_or("", str::trim);
    // Names of nodes and fields come in quotes.
    let name = near.trim_matches('"');
    match error.kind {
        QueryErrorKind::NodeType => format!("the grammar has no node `{name}`"),
        QueryErrorKind::Field => format!("the grammar has no field `{name}`"),
        QueryErrorKind::Capture => format!("`@{near}` is not a capture of the pattern"),
        QueryErrorKind::Predicate => format!("invalid predicate: {near}"),
        QueryErrorKind::Structure => format!("no tree can match the pattern `{near}`"),
        QueryErrorKind::Syntax => format!("syntax error near `{near}`"),
        QueryErrorKind::Language => near.to_owned(),
    }
}

/// Compiles the queries of one kind from their sources, for `Language` to call when it first
/// needs them; `None` when there are none.
pub(crate) type Compile<T> =
    fn(&tree_sitter::Language, &str, &[Source]) -> Result<Option<T>, QueryCompileError>;

pub(crate) struct HighlightQuery {
    pub query: Query,
    /// Role per capture index of `query`.
    pub roles: Vec<Option<Role>>,
}

pub(crate) struct InjectionQuery {
    pub query: Query,
    pub content: u32,
    /// Capture whose text names the language, when the query has one.
    pub language: Option<u32>,
    /// Language fixed by `#set! injection.language` per pattern.
    pub fixed_language: Vec<Option<Box<str>>>,
}

pub(crate) struct FoldQuery {
    pub query: Query,
    /// What the lines of a range hold, per capture index of `query`; `None`
    /// for captures that do not mark a range.
    pub kinds: Vec<Option<FoldKind>>,
}

/// What a capture of an indent query says about its node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IndentRole {
    /// The lines inside the node are indented one level deeper than its first line.
    Indent,
    /// A line that starts with the node goes back to the level of the line
    /// that opened the construct around it.
    Outdent,
}

pub(crate) struct IndentQuery {
    pub query: Query,
    pub roles: Vec<Option<IndentRole>>,
}

pub(crate) struct OutlineQuery {
    pub query: Query,
    /// Per capture index: `Some` for the capture of an item, with its kind.
    pub items: Vec<Option<OutlineKind>>,
    /// Per capture index: whether its text is part of the name.
    pub names: Vec<bool>,
    /// Per capture index: whether it marks the body of the item, where the name stops.
    pub bodies: Vec<bool>,
}

/// Capture names an outline query may use, besides `item` with a kind: the name, and the body
/// of the item, where a name that is the text before it stops.
const OUTLINE_NAME: &str = "name";
const OUTLINE_BODY: &str = "body";

/// How long the analysis of a query by tree-sitter may take. It can grow without bound for a
/// pattern that lists children of a node whose grammar allows many kinds of them in many
/// orders, and nothing can stop it once it runs, so the wait is given up and the query left out.
const COMPILE_BUDGET: Duration = Duration::from_secs(10);

/// The roles the folding query gives to captures: `fold`, and `fold.comment`,
/// `fold.imports` or `fold.region` for what the folded lines hold.
fn fold_kind(name: &str) -> Option<FoldKind> {
    match name {
        "fold" => Some(FoldKind::Other),
        "fold.comment" => Some(FoldKind::Comment),
        "fold.imports" => Some(FoldKind::Imports),
        "fold.region" => Some(FoldKind::Region),
        _ => None,
    }
}

fn indent_role(name: &str) -> Option<IndentRole> {
    match name {
        "indent" => Some(IndentRole::Indent),
        "outdent" => Some(IndentRole::Outdent),
        _ => None,
    }
}

/// The kind of item an outline capture selects: `item` alone or `item.<kind>`.
fn outline_item(name: &str) -> Option<OutlineKind> {
    match name.strip_prefix("item")? {
        "" => Some(OutlineKind::Object),
        rest => OutlineKind::from_name(rest.strip_prefix('.')?),
    }
}

/// How a query kind reads its captures: what a capture name is for, or `None`
/// where it is not one the kind uses.
pub(crate) fn capture_is_known(kind: QueryKind, name: &str) -> bool {
    match kind {
        // Names that drive the engine, and the ones the themes can color.
        QueryKind::Highlights => {
            role_for_capture(name).is_some() || name.starts_with(['_']) || is_hint(name)
        }
        QueryKind::Injections => {
            name.starts_with("injection.") || name.starts_with('_') || is_hint(name)
        }
        QueryKind::Folds => fold_kind(name).is_some(),
        QueryKind::Indents => indent_role(name).is_some(),
        QueryKind::Outline => {
            name == OUTLINE_NAME || name == OUTLINE_BODY || outline_item(name).is_some()
        }
    }
}

/// Captures that editors of other tools use for their own purposes and that
/// say nothing about colors.
fn is_hint(name: &str) -> bool {
    matches!(name, "spell" | "nospell" | "conceal" | "local" | "none") || name.starts_with("local.")
}

/// The sources of one query kind read and joined into the text that is
/// compiled, with where each one starts so that an error is reported against
/// the file it is in.
struct Joined<'a> {
    text: String,
    /// Each source and the row of the joined text its first line is on.
    pieces: Vec<(&'a Source, usize)>,
}

impl<'a> Joined<'a> {
    /// Reads `sources`; `None` when there are none.
    fn read(
        language: &str,
        kind: QueryKind,
        sources: &'a [Source],
    ) -> Result<Option<Self>, QueryCompileError> {
        if sources.is_empty() {
            return Ok(None);
        }
        let mut joined = Joined {
            text: String::new(),
            pieces: Vec::with_capacity(sources.len()),
        };
        let mut rows = 0;
        for source in sources {
            let piece = source.read().map_err(|error| {
                QueryCompileError::new(
                    language,
                    kind,
                    source,
                    format!("the file cannot be read: {error}"),
                )
            })?;
            joined.pieces.push((source, rows));
            joined.text.push_str(&piece);
            rows += piece.matches('\n').count();
            if !piece.ends_with('\n') {
                joined.text.push('\n');
                rows += 1;
            }
        }
        Ok(Some(joined))
    }

    /// Compiles the text against `grammar`.
    fn compile(
        &self,
        grammar: &tree_sitter::Language,
        language: &str,
        kind: QueryKind,
    ) -> Result<Query, QueryCompileError> {
        let Some(compiled) = compile_within_budget(grammar, &self.text) else {
            let (source, _) = self.pieces[0];
            let seconds = COMPILE_BUDGET.as_secs();
            return Err(QueryCompileError::new(
                language,
                kind,
                source,
                format!(
                    "tree-sitter needed more than {seconds} seconds to analyse the patterns, so the \
                     query is left out; a pattern that names a child of a node whose grammar lets \
                     it have many others can take exponentially longer for each one it names, so \
                     name fewer or match the child on its own"
                ),
            ));
        };
        compiled.map_err(|error| {
            let (source, first) = self
                .pieces
                .iter()
                .rev()
                .find(|(_, first)| *first <= error.row)
                .copied()
                .expect("the first source starts on row 0");
            let mut found = QueryCompileError::new(language, kind, source, plain_message(&error));
            found.line = Some(error.row - first + 1);
            found.column = Some(error.column + 1);
            found
        })
    }
}

/// Compiles `text`, or gives up waiting after [`COMPILE_BUDGET`] and returns `None`. A compile that
/// is given up keeps its thread until it ends, which costs a core and nothing else.
fn compile_within_budget(
    grammar: &tree_sitter::Language,
    text: &str,
) -> Option<Result<Query, QueryError>> {
    let (sender, receiver) = mpsc::channel();
    let (grammar_for_thread, text_for_thread) = (grammar.clone(), text.to_owned());
    let spawned = thread::Builder::new()
        .name("query-compile".to_owned())
        .spawn(move || {
            let _ = sender.send(Query::new(&grammar_for_thread, &text_for_thread));
        });
    if spawned.is_err() {
        return Some(Query::new(grammar, text));
    }
    receiver.recv_timeout(COMPILE_BUDGET).ok()
}

pub(crate) fn compile_highlights(
    grammar: &tree_sitter::Language,
    language: &str,
    sources: &[Source],
) -> Result<Option<HighlightQuery>, QueryCompileError> {
    let Some(joined) = Joined::read(language, QueryKind::Highlights, sources)? else {
        return Ok(None);
    };
    let query = joined.compile(grammar, language, QueryKind::Highlights)?;
    let roles = query
        .capture_names()
        .iter()
        .map(|name| role_for_capture(name))
        .collect();
    Ok(Some(HighlightQuery { query, roles }))
}

pub(crate) fn compile_injections(
    grammar: &tree_sitter::Language,
    language: &str,
    sources: &[Source],
) -> Result<Option<InjectionQuery>, QueryCompileError> {
    let Some(joined) = Joined::read(language, QueryKind::Injections, sources)? else {
        return Ok(None);
    };
    let query = joined.compile(grammar, language, QueryKind::Injections)?;
    let Some(content) = query.capture_index_for_name("injection.content") else {
        return Ok(None);
    };
    let language_capture = query.capture_index_for_name("injection.language");
    let fixed_language = (0..query.pattern_count())
        .map(|pattern| {
            query
                .property_settings(pattern)
                .iter()
                .find(|p| &*p.key == "injection.language")
                .and_then(|p| p.value.clone())
        })
        .collect();
    Ok(Some(InjectionQuery {
        query,
        content,
        language: language_capture,
        fixed_language,
    }))
}

pub(crate) fn compile_folds(
    grammar: &tree_sitter::Language,
    language: &str,
    sources: &[Source],
) -> Result<Option<FoldQuery>, QueryCompileError> {
    let Some(joined) = Joined::read(language, QueryKind::Folds, sources)? else {
        return Ok(None);
    };
    let query = joined.compile(grammar, language, QueryKind::Folds)?;
    let kinds = query.capture_names().iter().map(|n| fold_kind(n)).collect();
    Ok(Some(FoldQuery { query, kinds }))
}

pub(crate) fn compile_indents(
    grammar: &tree_sitter::Language,
    language: &str,
    sources: &[Source],
) -> Result<Option<IndentQuery>, QueryCompileError> {
    let Some(joined) = Joined::read(language, QueryKind::Indents, sources)? else {
        return Ok(None);
    };
    let query = joined.compile(grammar, language, QueryKind::Indents)?;
    let roles = query
        .capture_names()
        .iter()
        .map(|n| indent_role(n))
        .collect();
    Ok(Some(IndentQuery { query, roles }))
}

pub(crate) fn compile_outline(
    grammar: &tree_sitter::Language,
    language: &str,
    sources: &[Source],
) -> Result<Option<OutlineQuery>, QueryCompileError> {
    let Some(joined) = Joined::read(language, QueryKind::Outline, sources)? else {
        return Ok(None);
    };
    let query = joined.compile(grammar, language, QueryKind::Outline)?;
    let items = query
        .capture_names()
        .iter()
        .map(|n| outline_item(n))
        .collect();
    let names = query
        .capture_names()
        .iter()
        .map(|n| *n == OUTLINE_NAME)
        .collect();
    let bodies = query
        .capture_names()
        .iter()
        .map(|n| *n == OUTLINE_BODY)
        .collect();
    Ok(Some(OutlineQuery {
        query,
        items,
        names,
        bodies,
    }))
}
