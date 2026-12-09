//! Checking a language description without using it: that its grammar loads,
//! that each query compiles against it, and that the captures a query uses are
//! ones that something reads.

use std::path::PathBuf;

use crate::{
    LanguageRegistry,
    query::{self, QueryCompileError},
    spec::{Grammar, LanguageSpec, QueryKind, Source},
    wasm,
};

/// How serious a [`Problem`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// Something that does not work.
    Error,
    /// Something that works but probably not as intended.
    Warning,
}

/// One thing wrong with a language, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// How serious it is.
    pub severity: Severity,
    /// The file it is in, when it is in one.
    pub file: Option<PathBuf>,
    /// The line in that file, counted from 1.
    pub line: Option<usize>,
    /// What is wrong.
    pub message: String,
}

impl Problem {
    fn error(file: Option<PathBuf>, line: Option<usize>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            file,
            line,
            message: message.into(),
        }
    }

    fn warning(file: Option<PathBuf>, line: Option<usize>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            file,
            line,
            message: message.into(),
        }
    }
}

/// Checks `spec`: loads its grammar, compiles each of its queries against
/// it, and looks at the captures they use. A description with no grammar of its
/// own is checked against the bundled language of its name, as the registry
/// would extend it.
pub fn check(spec: &LanguageSpec, registry: &LanguageRegistry) -> Vec<Problem> {
    let mut problems = Vec::new();
    let grammar = match &spec.grammar {
        Some(Grammar::Native(grammar)) => Some(grammar()),
        Some(Grammar::Wasm { path, symbol }) => match wasm::load(path, symbol.as_deref()) {
            Ok(grammar) => Some(grammar),
            Err(error) => {
                problems.push(Problem::error(Some(error.path), None, error.reason));
                None
            }
        },
        None => registry
            .by_name(&spec.name)
            .and_then(|language| language.grammar().cloned()),
    };
    let queries = QueryKind::ALL
        .into_iter()
        .any(|kind| !spec.queries.of(kind).is_empty());
    if grammar.is_none() && spec.grammar.is_none() && queries {
        problems.push(Problem::error(
            None,
            None,
            format!(
                "language `{}` has queries but no grammar, and no bundled language has its name",
                spec.name
            ),
        ));
    }
    let Some(grammar) = grammar else {
        return problems;
    };
    for kind in QueryKind::ALL {
        for source in spec.queries.of(kind) {
            check_query(&grammar, spec, kind, source, &mut problems);
        }
    }
    problems
}

fn check_query(
    grammar: &tree_sitter::Language,
    spec: &LanguageSpec,
    kind: QueryKind,
    source: &Source,
    problems: &mut Vec<Problem>,
) {
    let file = source.file().map(Into::into);
    let text = match source.read() {
        Ok(text) => text.into_owned(),
        Err(error) => {
            let reason = if error.kind() == std::io::ErrorKind::NotFound {
                "the file does not exist".to_owned()
            } else {
                format!("the file cannot be read: {error}")
            };
            problems.push(Problem::error(file, None, reason));
            return;
        }
    };
    let one = std::slice::from_ref(source);
    let known = |name: &str| query::capture_is_known(kind, name);
    let found = match kind {
        QueryKind::Highlights => {
            query::compile_highlights(grammar, &spec.name, one).map(|q| q.map(|q| q.query))
        }
        QueryKind::Injections => {
            query::compile_injections(grammar, &spec.name, one).map(|q| q.map(|q| q.query))
        }
        QueryKind::Folds => {
            query::compile_folds(grammar, &spec.name, one).map(|q| q.map(|q| q.query))
        }
        QueryKind::Indents => {
            query::compile_indents(grammar, &spec.name, one).map(|q| q.map(|q| q.query))
        }
        QueryKind::Outline => {
            query::compile_outline(grammar, &spec.name, one).map(|q| q.map(|q| q.query))
        }
    };
    let query = match found {
        Ok(Some(query)) => query,
        // An injection query without `@injection.content` compiles to nothing.
        Ok(None) => {
            if kind == QueryKind::Injections {
                problems.push(Problem::error(
                    file,
                    None,
                    "no pattern captures `@injection.content`, so nothing is injected",
                ));
            }
            return;
        }
        Err(QueryCompileError {
            line,
            column,
            message,
            ..
        }) => {
            let at = column.map_or(String::new(), |column| format!(" (column {column})"));
            problems.push(Problem::error(file, line, format!("{message}{at}")));
            return;
        }
    };
    let names = query.capture_names();
    for name in names.iter().filter(|name| !known(name)) {
        let line = line_of_capture(&text, name);
        problems.push(match kind {
            QueryKind::Highlights => Problem::warning(
                file.clone(),
                line,
                format!("`@{name}` is not a class the themes color, so it paints nothing"),
            ),
            _ => Problem::error(
                file.clone(),
                line,
                format!(
                    "`@{name}` means nothing in {kind} queries; {}",
                    expected(kind)
                ),
            ),
        });
    }
    if let Some(missing) = missing_capture(kind, names) {
        problems.push(Problem::error(file, None, missing));
    }
}

/// What a kind of query reads, for the message about a capture it does not.
fn expected(kind: QueryKind) -> &'static str {
    match kind {
        QueryKind::Highlights => "use a name of a theme class",
        QueryKind::Injections => "use `@injection.content` and `@injection.language`",
        QueryKind::Folds => "use `@fold`, `@fold.comment`, `@fold.imports` or `@fold.region`",
        QueryKind::Indents => "use `@indent` and `@outdent`",
        QueryKind::Outline => "use `@item`, `@item.<kind>` and `@name`",
    }
}

/// What a query of `kind` needs and does not have, going by its captures.
fn missing_capture(kind: QueryKind, names: &[&str]) -> Option<String> {
    let has = |wanted: &dyn Fn(&str) -> bool| names.iter().any(|name| wanted(name));
    match kind {
        QueryKind::Folds if !has(&|n| n.starts_with("fold")) => {
            Some("no pattern captures `@fold`, so nothing folds".to_owned())
        }
        QueryKind::Indents if !has(&|n| n == "indent") => {
            Some("no pattern captures `@indent`, so nothing is indented".to_owned())
        }
        QueryKind::Outline if !has(&|n| n.starts_with("item")) => {
            Some("no pattern captures `@item`, so nothing is listed".to_owned())
        }
        QueryKind::Outline if !has(&|n| n == "name") => {
            Some("no pattern captures `@name`, so items have no name".to_owned())
        }
        _ => None,
    }
}

/// The first line of `text` that has the capture `@name`, counted from 1.
fn line_of_capture(text: &str, name: &str) -> Option<usize> {
    let needle = format!("@{name}");
    text.lines()
        .position(|line| {
            line.match_indices(&needle).any(|(at, _)| {
                line[at + needle.len()..]
                    .chars()
                    .next()
                    .is_none_or(|next| !(next.is_alphanumeric() || matches!(next, '_' | '-' | '.')))
            })
        })
        .map(|index| index + 1)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    fn rust_with(kind: QueryKind, text: &'static str) -> LanguageSpec {
        let mut spec = LanguageSpec {
            name: Cow::Borrowed("Rust"),
            ..LanguageSpec::default()
        };
        spec.queries.of_mut(kind).push(Source::Static(text));
        spec
    }

    fn problems(kind: QueryKind, text: &'static str) -> Vec<Problem> {
        check(&rust_with(kind, text), &LanguageRegistry::new())
    }

    #[test]
    fn a_sound_query_has_no_problems() {
        let sound = |kind, text| assert_eq!(problems(kind, text), []);
        sound(QueryKind::Highlights, "(identifier) @variable");
        sound(QueryKind::Folds, "(block) @fold");
        sound(
            QueryKind::Outline,
            "(function_item name: (identifier) @name) @item.function",
        );
        sound(
            QueryKind::Indents,
            "(block) @indent
\"}\" @outdent",
        );
    }

    #[test]
    fn a_node_the_grammar_lacks_is_reported_with_its_line() {
        let found = problems(
            QueryKind::Highlights,
            "(identifier) @variable\n\n(no_such_node) @keyword",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].line, Some(3));
        assert!(found[0].message.contains("no_such_node"), "{found:?}");
    }

    #[test]
    fn a_syntax_error_is_reported_with_its_line() {
        let found = problems(QueryKind::Folds, "(block) @fold\n(unclosed\n");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].line, Some(2));
    }

    #[test]
    fn captures_nothing_reads_are_pointed_out() {
        let found = problems(
            QueryKind::Highlights,
            "(identifier) @variable\n(string_literal) @strng",
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Warning);
        assert_eq!(found[0].line, Some(2));
        assert!(found[0].message.contains("@strng"));

        let found = problems(QueryKind::Folds, "(block) @fold\n(use_declaration) @foldd");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(found[0].line, Some(2));
    }

    #[test]
    fn a_query_must_have_what_its_kind_needs() {
        let found = problems(QueryKind::Outline, "(function_item) @item");
        assert!(
            found.iter().any(|p| p.message.contains("`@name`")),
            "{found:?}"
        );
        let found = problems(QueryKind::Injections, "(identifier) @variable");
        assert!(
            found
                .iter()
                .any(|p| p.message.contains("injection.content")),
            "{found:?}"
        );
    }

    #[test]
    fn the_expression_that_narrows_a_capture_must_be_one_with_a_group() {
        let narrowed = |kind, key: &str, expression: &str| {
            let text: &'static str = Box::leak(
                format!("((identifier) @variable (#set! {key} \"{expression}\"))").into_boxed_str(),
            );
            problems(kind, text)
        };
        assert_eq!(
            narrowed(QueryKind::Highlights, "highlight.match", "^(a)"),
            []
        );
        let found = narrowed(QueryKind::Highlights, "highlight.match", "^(a");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.contains("highlight.match"), "{found:?}");
        let found = narrowed(QueryKind::Highlights, "highlight.match", "^a");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.contains("no group"), "{found:?}");
    }

    #[test]
    fn a_missing_file_is_reported() {
        let mut spec = rust_with(QueryKind::Highlights, "");
        spec.queries.highlights = vec![Source::File("no/such/highlights.scm".into())];
        let found = check(&spec, &LanguageRegistry::new());
        assert_eq!(found.len(), 1);
        assert!(found[0].message.contains("does not exist"));
        assert!(found[0].file.is_some());
    }

    #[test]
    fn queries_without_any_grammar_are_an_error() {
        let mut spec = LanguageSpec {
            name: Cow::Borrowed("Vireotest Nowhere"),
            ..LanguageSpec::default()
        };
        spec.queries.folds.push(Source::Static("(a) @fold"));
        let found = check(&spec, &LanguageRegistry::new());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].message.contains("no grammar"));
    }
}
