//! Descriptions of languages: everything the registry needs to know about one,
//! whether Vireo ships it or an extension adds it.

use std::{
    borrow::Cow,
    fmt, io,
    path::{Path, PathBuf},
};

use vireo_editor_core::Typing;

/// Where the text of a query comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// Text compiled into Vireo.
    Static(&'static str),
    /// Text held in memory.
    Owned(String),
    /// A file, read when the query is compiled and not before, so that
    /// registering a language costs no I/O.
    File(PathBuf),
}

impl Source {
    /// The text of the query, read now when it is in a file.
    pub(crate) fn read(&self) -> io::Result<Cow<'_, str>> {
        match self {
            Self::Static(text) => Ok(Cow::Borrowed(text)),
            Self::Owned(text) => Ok(Cow::Borrowed(text)),
            Self::File(path) => std::fs::read_to_string(path).map(Cow::Owned),
        }
    }

    /// The file the text is read from, when it is one.
    pub fn file(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            _ => None,
        }
    }
}

/// The parser of a language.
#[derive(Clone)]
pub enum Grammar {
    /// A grammar compiled into Vireo.
    Native(fn() -> tree_sitter::Language),
    /// A grammar built to WebAssembly (`tree-sitter build --wasm`), read and
    /// compiled the first time a file of the language is parsed.
    Wasm {
        /// The `.wasm` file.
        path: PathBuf,
        /// Name the grammar was generated under: the part after `tree_sitter_`
        /// in the function it exports. Read from the file when not given.
        symbol: Option<String>,
    },
}

impl fmt::Debug for Grammar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(_) => f.write_str("Native"),
            Self::Wasm { path, symbol } => f
                .debug_struct("Wasm")
                .field("path", path)
                .field("symbol", symbol)
                .finish(),
        }
    }
}

impl PartialEq for Grammar {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Native(a), Self::Native(b)) => std::ptr::fn_addr_eq(*a, *b),
            (
                Self::Wasm { path, symbol },
                Self::Wasm {
                    path: other_path,
                    symbol: other_symbol,
                },
            ) => path == other_path && symbol == other_symbol,
            _ => false,
        }
    }
}

/// The kinds of query a language can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QueryKind {
    /// Colors: captures name what the text is.
    Highlights,
    /// Regions of other languages inside the text.
    Injections,
    /// Ranges that fold.
    Folds,
    /// How deep the lines inside a construct are indented.
    Indents,
    /// The named items of a file that breadcrumbs and pickers list.
    Outline,
}

impl QueryKind {
    /// Every kind of query.
    pub const ALL: [QueryKind; 5] = [
        QueryKind::Highlights,
        QueryKind::Injections,
        QueryKind::Folds,
        QueryKind::Indents,
        QueryKind::Outline,
    ];

    /// Name of the kind, as the manifest and messages call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Highlights => "highlights",
            Self::Injections => "injections",
            Self::Folds => "folds",
            Self::Indents => "indents",
            Self::Outline => "outline",
        }
    }
}

impl fmt::Display for QueryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The queries of a language, each a list of sources that are joined in order.
/// Later patterns win over earlier ones for the same text, so an extension's
/// additions to a bundled language come last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Queries {
    /// Patterns that color the text.
    pub highlights: Vec<Source>,
    /// Patterns that select regions of other languages.
    pub injections: Vec<Source>,
    /// Patterns that select the nodes that fold.
    pub folds: Vec<Source>,
    /// Patterns that select the nodes whose lines are indented.
    pub indents: Vec<Source>,
    /// Patterns that select the items of the outline.
    pub outline: Vec<Source>,
}

impl Queries {
    /// The sources of one kind.
    pub fn of(&self, kind: QueryKind) -> &[Source] {
        match kind {
            QueryKind::Highlights => &self.highlights,
            QueryKind::Injections => &self.injections,
            QueryKind::Folds => &self.folds,
            QueryKind::Indents => &self.indents,
            QueryKind::Outline => &self.outline,
        }
    }

    /// The sources of one kind, to add to.
    pub fn of_mut(&mut self, kind: QueryKind) -> &mut Vec<Source> {
        match kind {
            QueryKind::Highlights => &mut self.highlights,
            QueryKind::Injections => &mut self.injections,
            QueryKind::Folds => &mut self.folds,
            QueryKind::Indents => &mut self.indents,
            QueryKind::Outline => &mut self.outline,
        }
    }

    /// Adds the sources of `other` after the ones already here.
    pub fn extend(&mut self, mut other: Queries) {
        for kind in QueryKind::ALL {
            self.of_mut(kind).append(other.of_mut(kind));
        }
    }
}

/// What a language is. The registry holds one for each language, built from
/// Vireo's own table or from an extension's manifest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LanguageSpec {
    /// Display name, such as `"Rust"`.
    pub name: Cow<'static, str>,
    /// Lowercase names accepted by [`crate::LanguageRegistry::by_name`], for
    /// Markdown info strings and similar; the lowercase `name` always works.
    pub aliases: Vec<Cow<'static, str>>,
    /// File extensions without the dot.
    pub extensions: Vec<Cow<'static, str>>,
    /// Whole file names, each with at most one `*` standing for any run of
    /// characters: `.env.*` takes `.env.local` and `.env.example`. Lookup
    /// goes through the languages in order, so the first match wins.
    pub file_names: Vec<Cow<'static, str>>,
    /// Interpreter names recognised in a `#!` line, without version suffix.
    pub interpreters: Vec<Cow<'static, str>>,
    /// A regular expression that the first line of a file matches, for files
    /// that neither their name nor a `#!` line gives away.
    pub first_line: Option<Cow<'static, str>>,
    /// Prefix that comments out a line, including the separating space.
    pub line_comment: Option<Cow<'static, str>>,
    /// Opening and closing delimiters of a block comment.
    pub block_comment: Option<(Cow<'static, str>, Cow<'static, str>)>,
    /// The parser. A language without one is only named, not colored.
    pub grammar: Option<Grammar>,
    /// What the language's queries say.
    pub queries: Queries,
    /// How typing behaves; the editor's own rules when unset.
    pub typing: Option<Typing>,
    /// Internal grammars (Markdown's inline half) that are only reachable
    /// through injection.
    pub hidden: bool,
}

impl LanguageSpec {
    /// Applies what `extra` adds to this language: its names, associations
    /// and queries after the ones it has, and its comment delimiters and
    /// typing rules in place of the ones it has, where it sets them.
    pub fn extend(&mut self, extra: LanguageSpec) {
        merge(&mut self.aliases, extra.aliases);
        merge(&mut self.extensions, extra.extensions);
        merge(&mut self.file_names, extra.file_names);
        merge(&mut self.interpreters, extra.interpreters);
        self.first_line = extra.first_line.or(self.first_line.take());
        self.line_comment = extra.line_comment.or(self.line_comment.take());
        self.block_comment = extra.block_comment.or(self.block_comment.take());
        self.typing = extra.typing.or(self.typing.take());
        if self.grammar.is_none() {
            self.grammar = extra.grammar;
        }
        self.queries.extend(extra.queries);
    }
}

/// Adds the items of `extra` that `list` does not have yet.
fn merge(list: &mut Vec<Cow<'static, str>>, extra: Vec<Cow<'static, str>>) {
    for item in extra {
        if !list.iter().any(|have| have.eq_ignore_ascii_case(&item)) {
            list.push(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &'static str) -> LanguageSpec {
        LanguageSpec {
            name: name.into(),
            ..LanguageSpec::default()
        }
    }

    #[test]
    fn extending_adds_names_and_queries_after_the_existing_ones() {
        let mut base = spec("Rust");
        base.extensions.push("rs".into());
        base.queries.highlights.push(Source::Static("(a) @one"));
        base.line_comment = Some("// ".into());
        let mut extra = spec("Rust");
        extra.extensions = vec!["RS".into(), "rsx".into()];
        extra.queries.highlights.push(Source::Static("(b) @two"));
        extra.queries.folds.push(Source::Static("(c) @fold"));
        extra.block_comment = Some(("/*".into(), "*/".into()));
        base.extend(extra);
        assert_eq!(base.extensions, ["rs", "rsx"]);
        assert_eq!(
            base.queries.highlights,
            [Source::Static("(a) @one"), Source::Static("(b) @two")]
        );
        assert_eq!(base.queries.folds.len(), 1);
        assert_eq!(base.line_comment.as_deref(), Some("// "));
        assert!(base.block_comment.is_some());
    }

    #[test]
    fn an_extension_may_replace_the_comment_marker() {
        let mut base = spec("Rust");
        base.line_comment = Some("// ".into());
        let mut extra = spec("Rust");
        extra.line_comment = Some("//! ".into());
        base.extend(extra);
        assert_eq!(base.line_comment.as_deref(), Some("//! "));
    }

    #[test]
    fn sources_read_their_text_when_asked() {
        assert_eq!(Source::Static("(a) @b").read().expect("text"), "(a) @b");
        assert!(
            Source::File(PathBuf::from("no/such/query.scm"))
                .read()
                .is_err()
        );
    }
}
