//! Language lookup by name, file name, extension and shebang.

use std::{
    path::Path,
    sync::{Arc, OnceLock, PoisonError, RwLock},
};

use crate::{
    bundled,
    language::Language,
    spec::{Grammar, LanguageSpec, Queries},
};

/// What an extension adds to the languages: a language of its own, or more for
/// one that exists, whether Vireo ships it or another extension adds it.
#[derive(Clone, Debug)]
pub struct Contribution {
    /// Id of the extension, for messages.
    pub owner: String,
    /// The language. With the name of one that exists it extends that one.
    pub spec: LanguageSpec,
}

/// What a contribution does to the language of Vireo that has its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledEffect {
    /// The name of the language of Vireo.
    pub language: String,
    /// Whether the contribution replaces the grammar and the queries of the language, which it
    /// does when it brings a grammar of its own, or only adds to them.
    pub replaces: bool,
}

/// What `spec`, as a contribution, does to the bundled language it names, if it names one.
/// [`LanguageRegistry::configure`] does the same, so a page can say before the registry has.
pub fn bundled_effect(spec: &LanguageSpec) -> Option<BundledEffect> {
    let language = bundled::find(&spec.name)?;
    Some(BundledEffect {
        language: language.to_owned(),
        replaces: spec.grammar.is_some(),
    })
}

/// The description of every language Vireo ships, hidden ones included, in the order of
/// [`LanguageRegistry::names`]: what the registry starts from, before an extension or the user
/// changes it.
pub fn bundled_specs() -> Vec<LanguageSpec> {
    bundled::specs()
}

struct State {
    /// Every language, bundled ones first, in the order of
    /// [`LanguageRegistry::names`].
    languages: Vec<Arc<Language>>,
    /// The languages in the order their rules are tried: the ones extensions
    /// added or extended come first, so what an extension associates wins
    /// over what Vireo does.
    priority: Vec<Arc<Language>>,
}

impl State {
    fn bundled() -> Self {
        let languages: Vec<Arc<Language>> = bundled::specs()
            .into_iter()
            .map(|spec| Arc::new(Language::new(spec)))
            .collect();
        Self {
            priority: languages.clone(),
            languages,
        }
    }
}

pub(crate) struct RegistryInner {
    state: RwLock<State>,
}

impl RegistryInner {
    pub(crate) fn by_name(&self, name: &str) -> Option<Arc<Language>> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        state
            .priority
            .iter()
            .find(|language| answers_to(language.spec(), name))
            .cloned()
    }
}

/// Whether `name` is the name of the language or one of its aliases.
fn answers_to(spec: &LanguageSpec, name: &str) -> bool {
    spec.name.eq_ignore_ascii_case(name)
        || spec
            .aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(name))
}

/// The languages are built once per process so that injections can find
/// each other and queries compile once however many registries exist.
pub(crate) fn global() -> &'static RegistryInner {
    static INNER: OnceLock<RegistryInner> = OnceLock::new();
    INNER.get_or_init(|| RegistryInner {
        state: RwLock::new(State::bundled()),
    })
}

/// The languages and the rules that pick one for a file: the ones Vireo
/// ships, and the ones extensions add.
///
/// Cheap to build: grammars load and queries compile the first time a
/// language is used. All registries share the same [`Language`] values.
pub struct LanguageRegistry {
    inner: &'static RegistryInner,
}

impl Default for LanguageRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LanguageRegistry {
    /// Registers every bundled language.
    pub fn new() -> Self {
        Self { inner: global() }
    }

    /// Picks the language of a file.
    ///
    /// Tries the file name, then the extension (both case-insensitive), then
    /// the interpreter in a `#!` line, then the patterns languages give for
    /// the first line, all against `first_line`. Returns `None` for plain text.
    pub fn for_path(&self, path: &Path, first_line: Option<&str>) -> Option<Arc<Language>> {
        let file_name = path.file_name().and_then(|n| n.to_str());
        let extension = path.extension().and_then(|e| e.to_str());

        if let Some(name) = file_name
            && let Some(found) = self.find(|spec| {
                spec.file_names
                    .iter()
                    .any(|pattern| name_matches(pattern, name))
            })
        {
            return Some(found);
        }
        if let Some(ext) = extension
            && let Some(found) = self.find(|spec| {
                spec.extensions
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(ext))
            })
        {
            return Some(found);
        }
        let first_line = first_line?;
        if let Some(interpreter) = interpreter(first_line)
            && let Some(found) = self.find(|spec| {
                spec.interpreters
                    .iter()
                    .any(|candidate| *candidate == interpreter)
            })
        {
            return Some(found);
        }
        self.find_language(|language| language.matches_first_line(first_line))
    }

    /// Takes what extensions contribute, in place of what was contributed
    /// before; see [`configure`](Self::configure).
    pub fn set_contributions(&self, contributions: Vec<Contribution>) {
        self.configure(&[], contributions);
    }

    /// Takes what extensions contribute, in place of what was contributed
    /// before, and leaves out the bundled languages named in `disabled`, which
    /// files then do not get unless an extension provides them.
    ///
    /// A contribution that names a language that exists extends it:
    /// its associations and queries come after the ones it has, and its
    /// comment delimiters and typing rules replace them where it sets them.
    /// When it brings a grammar of its own for a bundled language, that grammar
    /// and its queries take the place of the bundled ones, which are written
    /// for another grammar. Any other contribution is a language of its own.
    ///
    /// A language whose description and files did not change keeps its value,
    /// and with it the grammar and queries it compiled; the others are made
    /// anew, so a document that holds one has to take the new one.
    pub fn configure(&self, disabled: &[&str], contributions: Vec<Contribution>) {
        let mut state = self
            .inner
            .state
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let mut specs: Vec<(LanguageSpec, bool)> = bundled::specs()
            .into_iter()
            .filter(|spec| {
                !disabled
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&spec.name))
            })
            .map(|spec| (spec, false))
            .collect();
        for Contribution { spec, .. } in contributions {
            match specs
                .iter_mut()
                .find(|(have, _)| answers_to(have, &spec.name))
            {
                Some((have, touched)) => {
                    if spec.grammar.is_some() && matches!(have.grammar, Some(Grammar::Native(_))) {
                        have.grammar = None;
                        have.queries = Queries::default();
                    }
                    have.extend(spec);
                    *touched = true;
                }
                None => specs.push((spec, true)),
            }
        }
        let languages: Vec<Arc<Language>> = specs
            .iter()
            .map(|(spec, _)| {
                let old = state
                    .languages
                    .iter()
                    .find(|old| old.name() == spec.name && old.is_current(spec));
                old.map_or_else(|| Arc::new(Language::new(spec.clone())), Arc::clone)
            })
            .collect();
        let (touched, rest): (Vec<_>, Vec<_>) = languages
            .iter()
            .zip(&specs)
            .partition(|(_, (_, touched))| *touched);
        let priority = touched
            .into_iter()
            .chain(rest)
            .map(|(language, _)| Arc::clone(language))
            .collect();
        *state = State {
            languages,
            priority,
        };
    }

    /// Finds a language by display name or alias, ignoring case.
    pub fn by_name(&self, name: &str) -> Option<Arc<Language>> {
        self.inner.by_name(name)
    }

    /// Display names of the languages a user can pick, in registration order.
    pub fn names(&self) -> Vec<String> {
        self.languages()
            .iter()
            .map(|language| language.name().to_owned())
            .collect()
    }

    /// The languages a user can pick, in registration order.
    pub fn languages(&self) -> Vec<Arc<Language>> {
        let state = self
            .inner
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        state
            .languages
            .iter()
            .filter(|language| !language.spec().hidden)
            .cloned()
            .collect()
    }

    fn find(&self, matches: impl Fn(&LanguageSpec) -> bool) -> Option<Arc<Language>> {
        self.find_language(|language| matches(language.spec()))
    }

    fn find_language(&self, matches: impl Fn(&Language) -> bool) -> Option<Arc<Language>> {
        let state = self
            .inner
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        state
            .priority
            .iter()
            .find(|language| !language.spec().hidden && matches(language))
            .cloned()
    }
}

/// Whether the file name `name` is `pattern`, ignoring case. A `*` in the
/// pattern stands for any run of characters, none included; a pattern holds
/// at most one, which covers the families of names tools use: `.env.*`,
/// `Dockerfile.*`, `*.env`.
fn name_matches(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern.eq_ignore_ascii_case(name),
        Some((prefix, suffix)) => {
            name.len() >= prefix.len() + suffix.len()
                && name.is_char_boundary(prefix.len())
                && name.is_char_boundary(name.len() - suffix.len())
                && name[..prefix.len()].eq_ignore_ascii_case(prefix)
                && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
        }
    }
}

/// Interpreter named by a `#!` line, without directory or version suffix:
/// `#!/usr/bin/env -S python3.12 -u` gives `python`.
fn interpreter(first_line: &str) -> Option<String> {
    let rest = first_line
        .trim_start_matches('\u{feff}')
        .strip_prefix("#!")?;
    let mut words = rest.split_whitespace();
    let mut program = words.next()?;
    if basename(program) == "env" {
        // Skip env's own options and `NAME=value` assignments.
        program = words.find(|w| !w.starts_with('-') && !w.contains('='))?;
    }
    let name = basename(program);
    let trimmed = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(if trimmed.is_empty() { name } else { trimmed }.to_ascii_lowercase())
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;
    use crate::spec::Source;

    fn detect(path: &str, first_line: Option<&str>) -> Option<String> {
        LanguageRegistry::new()
            .for_path(Path::new(path), first_line)
            .map(|l| l.name().to_owned())
    }

    #[test]
    fn extensions_map_to_languages() {
        let cases = [
            ("src/main.rs", "Rust"),
            ("Cargo.toml", "TOML"),
            ("a.json", "JSON"),
            ("a.jsonc", "JSONC"),
            ("a.properties", "Properties"),
            ("a.ini", "INI"),
            ("a.cfg", "INI"),
            ("a.dockerfile", "Dockerfile"),
            ("rules.mk", "Makefile"),
            ("a.js", "JavaScript"),
            ("a.mjs", "JavaScript"),
            ("a.cjs", "JavaScript"),
            ("a.jsx", "JavaScript"),
            ("a.ts", "TypeScript"),
            ("a.mts", "TypeScript"),
            ("a.cts", "TypeScript"),
            ("a.tsx", "TSX"),
            ("a.py", "Python"),
            ("a.pyi", "Python"),
            ("a.go", "Go"),
            ("a.java", "Java"),
            ("a.kt", "Kotlin"),
            ("a.kts", "Kotlin"),
            ("a.c", "C"),
            ("a.h", "C"),
            ("a.cc", "C++"),
            ("a.cpp", "C++"),
            ("a.cxx", "C++"),
            ("a.hpp", "C++"),
            ("a.hh", "C++"),
            ("a.hxx", "C++"),
            ("a.html", "HTML"),
            ("a.htm", "HTML"),
            ("a.css", "CSS"),
            ("a.scss", "SCSS"),
            ("a.sass", "Sass"),
            ("a.less", "Less"),
            ("App.vue", "Vue"),
            ("Page.svelte", "Svelte"),
            ("index.php", "PHP"),
            ("page.phtml", "PHP"),
            ("Program.cs", "C#"),
            ("script.csx", "C#"),
            ("app.rb", "Ruby"),
            ("tasks.rake", "Ruby"),
            ("my.gemspec", "Ruby"),
            ("schema.sql", "SQL"),
            ("deploy.ps1", "PowerShell"),
            ("module.psm1", "PowerShell"),
            ("manifest.psd1", "PowerShell"),
            ("main.dart", "Dart"),
            ("App.swift", "Swift"),
            ("a.sh", "Bash"),
            ("a.bash", "Bash"),
            ("a.zsh", "Bash"),
            ("a.yml", "YAML"),
            ("a.yaml", "YAML"),
            ("a.md", "Markdown"),
            ("a.markdown", "Markdown"),
            ("a.lua", "Lua"),
            ("init.luau", "Luau"),
            (".luaurc", "JSONC"),
        ];
        for (path, name) in cases {
            assert_eq!(detect(path, None).as_deref(), Some(name), "{path}");
        }
    }

    #[test]
    fn extensions_ignore_case() {
        assert_eq!(detect("MAIN.RS", None).as_deref(), Some("Rust"));
        assert_eq!(detect("Index.HTML", None).as_deref(), Some("HTML"));
        assert_eq!(detect("a.Tsx", None).as_deref(), Some("TSX"));
    }

    #[test]
    fn well_known_file_names() {
        for (path, name) in [
            ("Cargo.lock", "TOML"),
            ("/home/a/.bashrc", "Bash"),
            (".zshrc", "Bash"),
            (".profile", "Bash"),
            (".bash_profile", "Bash"),
            ("Gemfile", "Ruby"),
            ("/work/Rakefile", "Ruby"),
            ("Vagrantfile", "Ruby"),
            (".irbrc", "Ruby"),
        ] {
            assert_eq!(detect(path, None).as_deref(), Some(name), "{path}");
        }
    }

    #[test]
    fn shebang_decides_when_the_name_does_not() {
        for (line, name) in [
            ("#!/usr/bin/env python3", "Python"),
            ("#!/usr/bin/python3.12", "Python"),
            ("#!/usr/bin/env -S python3 -u", "Python"),
            ("#!/bin/sh", "Bash"),
            ("#!/bin/bash -e", "Bash"),
            ("#!/usr/bin/env zsh", "Bash"),
            ("#!/usr/bin/env node", "JavaScript"),
            ("#!/usr/bin/env lua", "Lua"),
            ("#!/usr/bin/env luau", "Luau"),
            ("#!/usr/bin/env ruby", "Ruby"),
            ("#!/usr/bin/ruby -w", "Ruby"),
            ("#!/usr/bin/env php", "PHP"),
            ("#!/usr/bin/env pwsh", "PowerShell"),
            ("#!/usr/bin/env dart", "Dart"),
        ] {
            assert_eq!(
                detect("script", Some(line)).as_deref(),
                Some(name),
                "{line}"
            );
        }
    }

    #[test]
    fn extension_wins_over_shebang() {
        assert_eq!(
            detect("tool.py", Some("#!/bin/sh")).as_deref(),
            Some("Python")
        );
    }

    #[test]
    fn unknown_input_is_plain_text() {
        assert_eq!(detect("notes.txt", None), None);
        assert_eq!(detect("README", None), None);
        assert_eq!(detect("LICENSE", None), None);
        assert_eq!(detect(".nvmrc", None), None);
        assert_eq!(detect("script", Some("not a shebang")), None);
        assert_eq!(detect("script", Some("#!/usr/bin/env perl")), None);
        assert_eq!(detect("script", Some("#!")), None);
        assert_eq!(detect("script", Some("")), None);
    }

    #[test]
    fn internal_grammars_are_not_selectable() {
        let registry = LanguageRegistry::new();
        assert!(registry.names().iter().all(|n| n != "Markdown Inline"));
        assert!(registry.by_name("markdown_inline").is_some());
        assert_eq!(registry.names().len(), 42);
    }

    #[test]
    fn names_and_aliases_resolve_ignoring_case() {
        let registry = LanguageRegistry::new();
        for (query, name) in [
            ("rust", "Rust"),
            ("Rust", "Rust"),
            ("RS", "Rust"),
            ("c++", "C++"),
            ("cpp", "C++"),
            ("ts", "TypeScript"),
            ("tsx", "TSX"),
            ("sh", "Bash"),
            ("yml", "YAML"),
            ("md", "Markdown"),
            ("py", "Python"),
            ("csharp", "C#"),
            ("cs", "C#"),
            ("rb", "Ruby"),
            ("postgres", "SQL"),
            ("mysql", "SQL"),
            ("pwsh", "PowerShell"),
            ("ps1", "PowerShell"),
        ] {
            assert_eq!(
                registry
                    .by_name(query)
                    .map(|l| l.name().to_owned())
                    .as_deref(),
                Some(name),
                "{query}"
            );
        }
        assert!(registry.by_name("cobol").is_none());
    }

    #[test]
    fn comment_tokens() {
        let registry = LanguageRegistry::new();
        let get = |name| registry.by_name(name).expect("bundled language");
        assert_eq!(get("rust").line_comment(), Some("// "));
        assert_eq!(get("rust").block_comment(), Some(("/*", "*/")));
        assert_eq!(get("json").line_comment(), None);
        assert_eq!(get("json").block_comment(), None);
        assert_eq!(get("css").line_comment(), None);
        assert_eq!(get("scss").line_comment(), Some("// "));
        assert_eq!(get("less").line_comment(), Some("// "));
        assert_eq!(get("sass").line_comment(), Some("// "));
        assert_eq!(get("css").block_comment(), Some(("/*", "*/")));
        assert_eq!(get("html").block_comment(), Some(("<!-- ", " -->")));
        assert_eq!(get("markdown").block_comment(), Some(("<!-- ", " -->")));
        assert_eq!(get("python").line_comment(), Some("# "));
        assert_eq!(get("lua").line_comment(), Some("-- "));
        assert_eq!(get("luau").line_comment(), Some("-- "));
        assert_eq!(get("luau").block_comment(), Some(("--[[", "]]")));
    }

    #[test]
    fn comment_tokens_of_the_application_languages() {
        let registry = LanguageRegistry::new();
        for (name, line, block) in [
            ("PHP", Some("// "), Some(("/*", "*/"))),
            ("C#", Some("// "), Some(("/*", "*/"))),
            ("Dart", Some("// "), Some(("/*", "*/"))),
            ("Swift", Some("// "), Some(("/*", "*/"))),
            ("SQL", Some("-- "), Some(("/*", "*/"))),
            ("PowerShell", Some("# "), Some(("<#", "#>"))),
            // Ruby's block comment has to stand on lines of its own, which wrapping cannot do.
            ("Ruby", Some("# "), None),
            ("Vue", None, Some(("<!-- ", " -->"))),
            ("Svelte", None, Some(("<!-- ", " -->"))),
        ] {
            let language = registry.by_name(name).expect(name);
            assert_eq!(language.line_comment(), line, "{name}");
            assert_eq!(language.block_comment(), block, "{name}");
        }
    }

    fn named(name: &'static str) -> LanguageSpec {
        LanguageSpec {
            name: Cow::Borrowed(name),
            ..LanguageSpec::default()
        }
    }

    /// A registry of its own with `contributions`: the shared one is used by
    /// every test of the process, which must not see them.
    fn contributed(contributions: Vec<Contribution>) -> LanguageRegistry {
        let inner: &'static RegistryInner = Box::leak(Box::new(RegistryInner {
            state: RwLock::new(State::bundled()),
        }));
        let registry = LanguageRegistry { inner };
        registry.set_contributions(contributions);
        registry
    }

    /// A registry of its own with the bundled languages `disabled` left out.
    fn without(disabled: &[&str], contributions: Vec<Contribution>) -> LanguageRegistry {
        let inner: &'static RegistryInner = Box::leak(Box::new(RegistryInner {
            state: RwLock::new(State::bundled()),
        }));
        let registry = LanguageRegistry { inner };
        registry.configure(disabled, contributions);
        registry
    }

    fn contribution(owner: &str, spec: LanguageSpec) -> Contribution {
        Contribution {
            owner: owner.to_owned(),
            spec,
        }
    }

    #[test]
    fn a_contribution_with_a_new_name_is_a_language_of_its_own() {
        let mut spec = named("Vireotest Alpha");
        spec.extensions.push(Cow::Borrowed("vtalpha"));
        spec.file_names.push(Cow::Borrowed("vt-alpha-*.cfg"));
        spec.aliases.push(Cow::Borrowed("vta"));
        let registry = contributed(vec![contribution("test.alpha", spec)]);
        assert_eq!(
            registry
                .for_path(Path::new("A.VTALPHA"), None)
                .map(|l| l.name().to_owned())
                .as_deref(),
            Some("Vireotest Alpha")
        );
        assert!(
            registry
                .for_path(Path::new("Vt-Alpha-1.cfg"), None)
                .is_some()
        );
        assert!(registry.by_name("VTA").is_some());
        assert!(registry.names().iter().any(|n| n == "Vireotest Alpha"));
        let added = registry.by_name("vireotest alpha").expect("added");
        assert!(!added.has_grammar());
        assert!(added.warm_up().is_ok());
    }

    #[test]
    fn removing_the_contributions_removes_the_languages() {
        let mut spec = named("Vireotest Beta");
        spec.extensions.push(Cow::Borrowed("vtbeta"));
        let registry = contributed(vec![contribution("test.beta", spec)]);
        assert!(registry.for_path(Path::new("a.vtbeta"), None).is_some());
        registry.set_contributions(Vec::new());
        assert!(registry.for_path(Path::new("a.vtbeta"), None).is_none());
        assert!(registry.by_name("Vireotest Beta").is_none());
    }

    #[test]
    fn a_contribution_with_the_name_of_a_bundled_language_extends_it() {
        let mut spec = named("makefile");
        spec.extensions.push(Cow::Borrowed("vtmake"));
        spec.queries
            .highlights
            .push(Source::Static("(variable_reference) @constant"));
        let registry = contributed(vec![contribution("test.make", spec)]);
        let found = registry
            .for_path(Path::new("a.vtmake"), None)
            .expect("associated");
        assert_eq!(found.name(), "Makefile");
        assert!(found.has_grammar());
        // The bundled rules and queries are still there, and the new query is added.
        assert!(registry.for_path(Path::new("rules.mk"), None).is_some());
        assert_eq!(
            found.queries().highlights.last(),
            Some(&Source::Static("(variable_reference) @constant"))
        );
        assert!(found.warm_up().is_ok());
    }

    #[test]
    fn contributed_rules_win_over_bundled_ones() {
        let mut spec = named("Vireotest Gamma");
        spec.extensions.push(Cow::Borrowed("rs"));
        let registry = contributed(vec![contribution("test.gamma", spec)]);
        assert_eq!(
            registry
                .for_path(Path::new("main.rs"), None)
                .map(|l| l.name().to_owned())
                .as_deref(),
            Some("Vireotest Gamma")
        );
    }

    #[test]
    fn the_first_line_can_decide_the_language() {
        let mut spec = named("Vireotest Delta");
        spec.first_line = Some(Cow::Borrowed(r"^//\s*vtdelta\b"));
        let registry = contributed(vec![contribution("test.delta", spec)]);
        let detect = |line| {
            registry
                .for_path(Path::new("notes"), Some(line))
                .map(|l| l.name().to_owned())
        };
        assert_eq!(detect("// vtdelta v2").as_deref(), Some("Vireotest Delta"));
        assert_eq!(detect("// something else"), None);
    }

    #[test]
    fn an_unchanged_contribution_keeps_its_language() {
        let mut spec = named("Vireotest Epsilon");
        spec.extensions.push(Cow::Borrowed("vteps"));
        let registry = contributed(vec![contribution("test.epsilon", spec.clone())]);
        let first = registry.by_name("Vireotest Epsilon").expect("added");
        registry.set_contributions(vec![contribution("test.epsilon", spec.clone())]);
        let second = registry.by_name("Vireotest Epsilon").expect("still there");
        assert!(Arc::ptr_eq(&first, &second));
        // The bundled languages are not made again either.
        let bundled = registry.by_name("rust").expect("bundled");
        registry.set_contributions(vec![contribution("test.epsilon", spec)]);
        assert!(Arc::ptr_eq(
            &bundled,
            &registry.by_name("rust").expect("bundled")
        ));
    }

    #[test]
    fn a_disabled_bundled_language_is_gone_with_its_names_and_rules() {
        let registry = without(&["Rust", "markdown", "Markdown Inline"], Vec::new());
        assert!(registry.for_path(Path::new("main.rs"), None).is_none());
        assert!(registry.by_name("rust").is_none());
        assert!(registry.by_name("rs").is_none());
        assert!(registry.by_name("Markdown").is_none());
        assert!(registry.by_name("markdown_inline").is_none());
        assert!(registry.names().iter().all(|name| name != "Rust"));
        // What is not disabled is as it was.
        assert_eq!(
            registry
                .for_path(Path::new("a.py"), None)
                .map(|l| l.name().to_owned())
                .as_deref(),
            Some("Python")
        );
        assert_eq!(registry.names().len(), 40);
        assert!(registry.for_path(Path::new("a.md"), None).is_none());
    }

    #[test]
    fn enabling_a_language_again_brings_it_back_and_keeps_the_others() {
        let registry = without(&["Rust"], Vec::new());
        let python = registry.by_name("python").expect("bundled");
        registry.configure(&[], Vec::new());
        assert!(registry.for_path(Path::new("main.rs"), None).is_some());
        assert_eq!(registry.names().len(), 42);
        // The languages that stayed are not made again, so what they compiled is kept.
        assert!(Arc::ptr_eq(
            &python,
            &registry.by_name("python").expect("bundled")
        ));
    }

    #[test]
    fn a_disabled_language_that_an_extension_names_is_the_extensions_own() {
        let mut spec = named("Rust");
        spec.extensions.push(Cow::Borrowed("rsx"));
        let registry = without(&["Rust"], vec![contribution("test.rust", spec)]);
        let found = registry
            .for_path(Path::new("a.rsx"), None)
            .expect("the extension provides it");
        assert_eq!(found.name(), "Rust");
        // Nothing of the bundled language is left: not its file extension, not its grammar.
        assert!(registry.for_path(Path::new("main.rs"), None).is_none());
        assert!(!found.has_grammar());
    }

    fn wasm_grammar() -> Grammar {
        Grammar::Wasm {
            path: std::path::PathBuf::from("no/such/grammar.wasm"),
            symbol: None,
        }
    }

    #[test]
    fn a_contribution_with_a_grammar_replaces_the_bundled_grammar_and_queries() {
        let mut spec = named("rust");
        spec.grammar = Some(wasm_grammar());
        spec.extensions.push(Cow::Borrowed("rsx"));
        spec.queries
            .highlights
            .push(Source::Static("(identifier) @variable"));
        let registry = contributed(vec![contribution("test.rust", spec)]);
        let found = registry
            .for_path(Path::new("a.rsx"), None)
            .expect("associated");
        assert_eq!(found.name(), "Rust");
        assert_eq!(found.spec().grammar, Some(wasm_grammar()));
        // The bundled queries were written for the bundled grammar, so they are not kept.
        assert_eq!(
            found.queries().highlights,
            [Source::Static("(identifier) @variable")]
        );
        // The language is still the one Vireo has: files, names and comments stay.
        assert!(registry.for_path(Path::new("main.rs"), None).is_some());
        assert!(registry.by_name("rs").is_some());
        assert_eq!(found.line_comment(), Some("// "));
    }

    #[test]
    fn a_second_extension_with_a_grammar_does_not_take_the_first_ones_place() {
        let mut first = named("Rust");
        first.grammar = Some(wasm_grammar());
        first.queries.highlights.push(Source::Static("(a) @one"));
        let mut second = named("Rust");
        second.grammar = Some(Grammar::Wasm {
            path: std::path::PathBuf::from("other.wasm"),
            symbol: None,
        });
        second.queries.highlights.push(Source::Static("(b) @two"));
        let registry = contributed(vec![
            contribution("test.first", first),
            contribution("test.second", second),
        ]);
        let found = registry.by_name("rust").expect("bundled");
        assert_eq!(found.spec().grammar, Some(wasm_grammar()));
        assert_eq!(
            found.queries().highlights,
            [Source::Static("(a) @one"), Source::Static("(b) @two")]
        );
    }

    #[test]
    fn what_a_contribution_does_to_a_bundled_language_is_known_without_a_registry() {
        let mut adds = named("MAKE");
        adds.extensions.push(Cow::Borrowed("vtmake"));
        assert_eq!(
            bundled_effect(&adds),
            Some(BundledEffect {
                language: "Makefile".to_owned(),
                replaces: false
            })
        );
        let mut replaces = named("rs");
        replaces.grammar = Some(wasm_grammar());
        assert_eq!(
            bundled_effect(&replaces),
            Some(BundledEffect {
                language: "Rust".to_owned(),
                replaces: true
            })
        );
        assert_eq!(bundled_effect(&named("Vireotest Zeta")), None);
    }

    #[test]
    fn the_bundled_specs_are_the_languages_the_registry_starts_from() {
        let specs = bundled_specs();
        assert_eq!(specs.len(), 43);
        assert_eq!(specs.iter().filter(|spec| spec.hidden).count(), 1);
        assert_eq!(specs[0].name, "Rust");
    }
}
