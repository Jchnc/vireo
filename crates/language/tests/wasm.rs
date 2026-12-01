//! A language whose grammar is a WebAssembly module: the KDL pack of
//! `examples/extensions`, run through the same registry as the bundled ones.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, atomic::AtomicBool},
    thread,
};

use ropey::Rope;
use vireo_language::{
    Contribution, Grammar, Highlight, Language, LanguageRegistry, LanguageSpec, LoadProblem,
    OutlineKind, ProblemKind, Queries, QueryKind, Source, Syntax, check,
};

fn pack() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/extensions/kdl-language")
}

fn kdl_spec() -> LanguageSpec {
    let dir = pack();
    let mut spec = LanguageSpec {
        name: Cow::Borrowed("KDL"),
        extensions: vec![Cow::Borrowed("kdl")],
        grammar: Some(Grammar::Wasm {
            path: dir.join("grammar/kdl.wasm"),
            symbol: None,
        }),
        ..LanguageSpec::default()
    };
    for (kind, file) in [
        (QueryKind::Highlights, "highlights.scm"),
        (QueryKind::Folds, "folds.scm"),
        (QueryKind::Indents, "indents.scm"),
        (QueryKind::Outline, "outline.scm"),
    ] {
        spec.queries
            .of_mut(kind)
            .push(Source::File(dir.join("queries").join(file)));
    }
    spec
}

/// The registry is shared by the tests of this file, and each one sets what it
/// contributes; this keeps them from replacing one another's languages
/// between setting them and looking them up.
static REGISTRY: Mutex<()> = Mutex::new(());

/// The registered language that `spec` describes.
fn registered(spec: LanguageSpec) -> Arc<Language> {
    let _held = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    let name = spec.name.clone();
    let registry = LanguageRegistry::new();
    registry.set_contributions(vec![Contribution {
        owner: "test".to_owned(),
        spec,
    }]);
    let language = registry.by_name(&name).expect("contributed");
    registry.set_contributions(Vec::new());
    language
}

fn kdl() -> Arc<Language> {
    registered(kdl_spec())
}

fn sample() -> String {
    std::fs::read_to_string(pack().join("samples/server.kdl")).expect("sample")
}

fn parse(language: &Arc<Language>, text: &str) -> (Rope, Syntax) {
    let rope = Rope::from_str(text);
    let syntax = Syntax::parse(Arc::clone(language), &rope, None, &AtomicBool::new(false))
        .expect("the grammar loads and parses");
    (rope, syntax)
}

#[test]
fn the_pack_passes_the_checks() {
    let problems = check(&kdl_spec(), &LanguageRegistry::new());
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn files_are_colored_by_the_grammar_and_queries_of_the_pack() {
    let text = sample();
    let (rope, syntax) = parse(&kdl(), &text);
    let spans = syntax.highlights(&rope, 0..text.len());
    let class_of = |needle: &str| {
        let at = text.find(needle).unwrap_or_else(|| panic!("{needle}"));
        spans
            .iter()
            .find(|span| span.range.contains(&at))
            .map(|span| span.highlight)
    };
    assert_eq!(class_of("workers"), Some(Highlight::Tag));
    assert_eq!(class_of("port"), Some(Highlight::Property));
    assert_eq!(class_of("8080"), Some(Highlight::Number));
    assert_eq!(class_of("\"0.0.0.0\""), Some(Highlight::String));
    assert_eq!(class_of("duration"), Some(Highlight::Type));
    assert_eq!(class_of("// A service"), Some(Highlight::Comment));
    assert_eq!(class_of("#true"), Some(Highlight::Constant));
}

#[test]
fn folds_come_from_the_folds_query() {
    let text = sample();
    let (rope, syntax) = parse(&kdl(), &text);
    let folds = syntax.fold_ranges(&rope);
    let line_of = |needle: &str| {
        text[..text.find(needle).expect(needle)]
            .matches('\n')
            .count()
    };
    // The block of the service starts on its own line and reaches the closing brace.
    assert!(
        folds
            .iter()
            .any(|fold| fold.start == line_of("service \"api\"") && fold.end >= line_of("workers")),
        "{folds:?}"
    );
    // A block comment folds.
    assert!(
        folds.iter().any(|fold| fold.start == line_of("/*\n")),
        "{folds:?}"
    );
}

#[test]
fn the_outline_lists_the_nodes_that_have_a_block() {
    let text = sample();
    let (rope, syntax) = parse(&kdl(), &text);
    let outline = syntax.outline(&rope);
    let names: Vec<(&str, usize)> = outline
        .iter()
        .map(|item| (item.name.as_str(), item.depth))
        .collect();
    assert_eq!(
        names,
        [
            ("service \"api\"", 0),
            ("tls", 1),
            ("routes", 1),
            ("route \"/health\" method=\"GET\"", 2),
            ("route \"/users/:id\" method=\"GET\"", 2),
            ("limits", 1),
            ("output \"eDP-1\"", 0),
        ]
    );
    assert!(outline.iter().all(|item| item.kind == OutlineKind::Module));
    let service = &outline[0];
    assert!(text[service.scope.clone()].starts_with("service"));
    assert_eq!(&text[service.name_range.clone()], "service");
}

#[test]
fn a_new_line_inside_a_block_is_indented_one_level_deeper() {
    let text = "service {\n    listen 80\n}\n";
    let (rope, syntax) = parse(&kdl(), text);
    let after_brace = text.find('{').expect("brace") + 1;
    assert_eq!(syntax.indent_column(&rope, after_brace, 4), Some(4));
    // At the end of an indented line the block is still the innermost.
    let line_end = text.find("80").expect("80") + 2;
    assert_eq!(syntax.indent_column(&rope, line_end, 4), Some(4));
    // Before the closing brace the line goes back to the level of the opener.
    let before_close = text.rfind('}').expect("closer");
    assert_eq!(syntax.indent_column(&rope, before_close, 4), Some(0));
    // After the block there is nothing to indent.
    assert_eq!(syntax.indent_column(&rope, text.len(), 4), None);
}

#[test]
fn parsers_on_several_threads_share_one_compiled_grammar() {
    let language = kdl();
    let text = sample();
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let (language, text) = (Arc::clone(&language), text.clone());
            thread::spawn(move || {
                let (rope, syntax) = parse(&language, &text);
                syntax.highlights(&rope, 0..text.len()).len()
            })
        })
        .collect();
    let counts: Vec<usize> = handles
        .into_iter()
        .map(|h| h.join().expect("thread"))
        .collect();
    assert!(counts[0] > 20);
    assert!(counts.iter().all(|count| *count == counts[0]));
}

#[test]
fn an_edit_is_parsed_incrementally_and_colors_the_new_text() {
    let language = kdl();
    let text = "node 1\n";
    let (rope, syntax) = parse(&language, text);
    let mut edited = rope.clone();
    edited.insert(6, "2");
    let change = vireo_editor_core::TextChange {
        start: 6,
        old_end: 6,
        new_end: 7,
        start_point: vireo_editor_core::Point { row: 0, column: 6 },
        old_end_point: vireo_editor_core::Point { row: 0, column: 6 },
        new_end_point: vireo_editor_core::Point { row: 0, column: 7 },
    };
    let next = Syntax::parse(
        language,
        &edited,
        Some((&syntax, &[change])),
        &AtomicBool::new(false),
    )
    .expect("parsed");
    let spans = next.highlights(&edited, 0..edited.len_bytes());
    assert!(
        spans
            .iter()
            .any(|s| s.highlight == Highlight::Number && s.range == (5..7))
    );
}

#[test]
fn a_broken_grammar_file_leaves_the_language_uncolored() {
    let dir = tempfile::tempdir().expect("temp dir");
    let broken = dir.path().join("broken.wasm");
    std::fs::write(&broken, b"definitely not a module").expect("write");
    let mut spec = kdl_spec();
    spec.name = Cow::Borrowed("Vireotest Broken");
    spec.grammar = Some(Grammar::Wasm {
        path: broken,
        symbol: None,
    });
    spec.queries = Queries::default();
    let language = registered(spec);
    let error = language.warm_up().expect_err("the grammar does not load");
    assert!(error.to_string().contains("not a WebAssembly"), "{error}");
    assert!(
        Syntax::parse(
            language,
            &Rope::from_str("a"),
            None,
            &AtomicBool::new(false)
        )
        .is_none()
    );
}

/// What the sink of problems was told, by every test of this file.
static TOLD: Mutex<Vec<LoadProblem>> = Mutex::new(Vec::new());

fn told_about(language: &str) -> Vec<LoadProblem> {
    vireo_language::set_problem_sink(|problem| {
        TOLD.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(problem);
    });
    TOLD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter(|problem| problem.language == language)
        .cloned()
        .collect()
}

#[test]
fn a_grammar_that_does_not_load_is_told_with_its_file() {
    // The sink is set before the language is used, as the application does at start.
    told_about("");
    let dir = tempfile::tempdir().expect("temp dir");
    let broken = dir.path().join("no-grammar.wasm");
    std::fs::write(&broken, b"nothing like a module").expect("write");
    let mut spec = kdl_spec();
    spec.name = Cow::Borrowed("Vireotest Told Grammar");
    spec.grammar = Some(Grammar::Wasm {
        path: broken.clone(),
        symbol: None,
    });
    spec.queries = Queries::default();
    registered(spec).warm_up().expect_err("does not load");
    let told = told_about("Vireotest Told Grammar");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].kind, ProblemKind::Grammar);
    assert_eq!(told[0].file, broken);
    assert!(told[0].message.contains("not a WebAssembly"));
}

#[test]
fn a_query_that_does_not_compile_is_told_with_its_line() {
    told_about("");
    let dir = tempfile::tempdir().expect("temp dir");
    let query = dir.path().join("highlights.scm");
    std::fs::write(&query, "(node) @tag\n(no_such_node) @keyword\n").expect("write");
    let mut spec = kdl_spec();
    spec.name = Cow::Borrowed("Vireotest Told Query");
    spec.queries = Queries::default();
    spec.queries.highlights.push(Source::File(query.clone()));
    registered(spec).warm_up().expect_err("does not compile");
    let told = told_about("Vireotest Told Query");
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0].kind, ProblemKind::Query(QueryKind::Highlights));
    assert_eq!(told[0].file, query);
    assert_eq!(told[0].line, Some(2));
}

#[test]
fn bundled_languages_tell_nothing() {
    told_about("");
    let rust = LanguageRegistry::new().by_name("rust").expect("bundled");
    assert!(rust.warm_up().is_ok());
    assert_eq!(told_about("Rust"), []);
}

/// A pattern that names a child of the KDL `node`, which its grammar lets have many others in
/// many orders, took tree-sitter minutes to analyse and nothing could stop it, so a query with
/// one kept a core busy for as long. The analysis is bounded now: the query compiles, and does
/// so quickly.
#[test]
fn a_pattern_that_is_costly_to_analyse_still_compiles_and_matches() {
    let dir = tempfile::tempdir().expect("temp dir");
    let query = dir.path().join("highlights.scm");
    std::fs::write(
        &query,
        "(node (identifier) (node_field)) @tag\n(node (node_field) (node_field) (node_field)) @tag\n(identifier) @variable\n",
    )
    .expect("write");
    let mut spec = kdl_spec();
    spec.name = Cow::Borrowed("Vireotest Costly Analysis");
    spec.queries = Queries::default();
    spec.queries.highlights.push(Source::File(query));
    let started = std::time::Instant::now();
    let language = registered(spec);
    language.warm_up().expect("compiles");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "took {:?}",
        started.elapsed()
    );
    let (rope, syntax) = parse(&language, "server alpha=1 {\n    child\n}\n");
    let colored = syntax.highlights(&rope, 0..rope.len_bytes());
    assert!(colored.iter().any(|span| span.highlight == Highlight::Tag));
}
