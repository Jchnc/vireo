//! Language lookup by name, file name, extension and shebang.

use std::{
    path::Path,
    sync::{Arc, OnceLock, PoisonError, RwLock},
};

use crate::language::{DEFS, Def, Language};

pub(crate) struct RegistryInner {
    languages: Vec<Arc<Language>>,
}

impl RegistryInner {
    pub(crate) fn by_name(&self, name: &str) -> Option<Arc<Language>> {
        self.languages
            .iter()
            .find(|l| {
                let def = l.def();
                def.name.eq_ignore_ascii_case(name)
                    || def.aliases.iter().any(|a| a.eq_ignore_ascii_case(name))
            })
            .cloned()
    }
}

/// File names and extensions added at run time, such as by extensions;
/// they are checked before the bundled rules.
struct Association {
    language: Arc<Language>,
    extensions: Vec<String>,
    file_names: Vec<String>,
}

fn associations() -> &'static RwLock<Vec<Association>> {
    static ASSOCIATIONS: OnceLock<RwLock<Vec<Association>>> = OnceLock::new();
    ASSOCIATIONS.get_or_init(|| RwLock::new(Vec::new()))
}

/// The languages are built once per process so that injections can find
/// each other and queries compile once however many registries exist.
pub(crate) fn global() -> &'static RegistryInner {
    static INNER: OnceLock<RegistryInner> = OnceLock::new();
    INNER.get_or_init(|| RegistryInner {
        languages: DEFS
            .iter()
            .map(|def| Arc::new(Language::new(def)))
            .collect(),
    })
}

/// The bundled languages and the rules that pick one for a file.
///
/// Cheap to build: grammars are plain function pointers and queries compile
/// the first time a language is used. All registries share the same
/// [`Language`] values.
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
    /// the `#!` line given as `first_line`. Returns `None` for plain text.
    pub fn for_path(&self, path: &Path, first_line: Option<&str>) -> Option<Arc<Language>> {
        let file_name = path.file_name().and_then(|n| n.to_str());
        let extension = path.extension().and_then(|e| e.to_str());

        {
            let added = associations()
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            let matches = |names: &[String], candidate: Option<&str>, pattern: bool| {
                candidate.is_some_and(|candidate| {
                    names.iter().any(|name| {
                        if pattern {
                            name_matches(name, candidate)
                        } else {
                            name.eq_ignore_ascii_case(candidate)
                        }
                    })
                })
            };
            if let Some(found) = added
                .iter()
                .find(|a| matches(&a.file_names, file_name, true))
                .or_else(|| {
                    added
                        .iter()
                        .find(|a| matches(&a.extensions, extension, false))
                })
            {
                return Some(Arc::clone(&found.language));
            }
        }

        if let Some(name) = file_name
            && let Some(found) = self.find(|d| {
                d.file_names
                    .iter()
                    .any(|pattern| name_matches(pattern, name))
            })
        {
            return Some(found);
        }
        if let Some(ext) = extension
            && let Some(found) = self.find(|d| {
                d.extensions
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(ext))
            })
        {
            return Some(found);
        }
        let interpreter = interpreter(first_line?)?;
        self.find(|d| d.interpreters.contains(&interpreter.as_str()))
    }

    /// Opens files with these extensions (without the dot) or exact names
    /// as `language`, ahead of the bundled rules. Returns false when no
    /// such language exists.
    pub fn associate(&self, language: &str, extensions: &[String], file_names: &[String]) -> bool {
        let Some(language) = self.by_name(language) else {
            return false;
        };
        associations()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Association {
                language,
                extensions: extensions.to_vec(),
                file_names: file_names.to_vec(),
            });
        true
    }

    /// Forgets every association added with [`LanguageRegistry::associate`].
    pub fn clear_associations(&self) {
        associations()
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Finds a language by display name or alias, ignoring case.
    pub fn by_name(&self, name: &str) -> Option<Arc<Language>> {
        self.inner.by_name(name)
    }

    /// Display names of the languages a user can pick, in registration order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.inner
            .languages
            .iter()
            .filter(|l| !l.def().hidden)
            .map(|l| l.name())
    }

    fn find(&self, matches: impl Fn(&Def) -> bool) -> Option<Arc<Language>> {
        self.inner
            .languages
            .iter()
            .find(|l| !l.def().hidden && matches(l.def()))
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

    #[test]
    fn associations_win_over_bundled_rules() {
        let registry = LanguageRegistry::new();
        assert!(
            registry
                .for_path(Path::new("a.vireotestrs"), None)
                .is_none()
        );
        assert!(registry.associate("Rust", &["vireotestrs".to_owned()], &[]));
        assert!(registry.associate("Rust", &[], &["vireo-test-*.cfg".to_owned()]));
        assert_eq!(
            registry
                .for_path(Path::new("Vireo-Test-1.cfg"), None)
                .map(|l| l.name().to_owned())
                .as_deref(),
            Some("Rust")
        );
        assert!(!registry.associate("No Such Language", &[], &[]));
        let found = registry
            .for_path(Path::new("A.VIREOTESTRS"), None)
            .expect("associated");
        assert_eq!(found.name(), "Rust");
    }

    use super::*;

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
            ("a.scss", "CSS"),
            ("a.less", "CSS"),
            ("App.vue", "HTML"),
            ("Page.svelte", "HTML"),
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
        assert_eq!(detect("script", Some("#!/usr/bin/env ruby")), None);
        assert_eq!(detect("script", Some("#!")), None);
        assert_eq!(detect("script", Some("")), None);
    }

    #[test]
    fn internal_grammars_are_not_selectable() {
        let registry = LanguageRegistry::new();
        assert!(registry.names().all(|n| n != "Markdown Inline"));
        assert!(registry.by_name("markdown_inline").is_some());
        assert_eq!(registry.names().count(), 30);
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
        assert_eq!(get("css").block_comment(), Some(("/*", "*/")));
        assert_eq!(get("html").block_comment(), Some(("<!-- ", " -->")));
        assert_eq!(get("markdown").block_comment(), Some(("<!-- ", " -->")));
        assert_eq!(get("python").line_comment(), Some("# "));
        assert_eq!(get("lua").line_comment(), Some("-- "));
        assert_eq!(get("luau").line_comment(), Some("-- "));
        assert_eq!(get("luau").block_comment(), Some(("--[[", "]]")));
    }
}
