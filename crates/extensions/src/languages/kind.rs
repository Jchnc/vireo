//! The kinds of language feature an extension can provide, and the selector
//! that scopes a provider to languages and files.

use std::time::Duration;

use globset::{Glob, GlobBuilder, GlobSet, GlobSetBuilder};

/// A language feature an extension provides with `vireo.languages.register_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    /// Items offered while typing.
    Completion,
    /// The popup over a word.
    Hover,
    /// Where a symbol is defined.
    Definition,
    /// Where a symbol is used.
    References,
    /// The outline of a document.
    Symbols,
    /// Quick fixes and refactorings.
    CodeActions,
    /// Formatting the whole document.
    Format,
    /// Formatting a range of the document.
    FormatRange,
    /// Text shown inside the code.
    InlayHints,
    /// Clickable text after a declaration.
    CodeLens,
    /// The parameters of the call around the cursor.
    SignatureHelp,
    /// Ghost text after the cursor.
    InlineCompletion,
    /// Lines that can be folded.
    Folding,
}

impl ProviderKind {
    /// Every kind, in the order the API lists them.
    pub const ALL: [Self; 13] = [
        Self::Completion,
        Self::Hover,
        Self::Definition,
        Self::References,
        Self::Symbols,
        Self::CodeActions,
        Self::Format,
        Self::FormatRange,
        Self::InlayHints,
        Self::CodeLens,
        Self::SignatureHelp,
        Self::InlineCompletion,
        Self::Folding,
    ];

    /// The name after `register_` in the script API.
    pub fn name(self) -> &'static str {
        match self {
            Self::Completion => "completion",
            Self::Hover => "hover",
            Self::Definition => "definition",
            Self::References => "references",
            Self::Symbols => "symbols",
            Self::CodeActions => "code_actions",
            Self::Format => "formatter",
            Self::FormatRange => "range_formatter",
            Self::InlayHints => "inlay_hints",
            Self::CodeLens => "code_lens",
            Self::SignatureHelp => "signature_help",
            Self::InlineCompletion => "inline_completion",
            Self::Folding => "folding",
        }
    }

    /// How long a provider of this kind has, from the request to the answer, unless it asks
    /// for another time with `timeout_ms`. What the person is waiting for gets the least.
    pub fn deadline(self) -> Duration {
        Duration::from_millis(match self {
            Self::Completion => 150,
            Self::Hover | Self::SignatureHelp => 300,
            Self::Definition | Self::References | Self::Symbols => 1000,
            Self::CodeActions | Self::InlayHints | Self::CodeLens | Self::Folding => 500,
            Self::Format | Self::FormatRange => 2000,
            Self::InlineCompletion => 3000,
        })
    }

    pub(crate) fn bit(self) -> u32 {
        1 << self as u32
    }
}

/// Which documents a provider is for: some languages, and files whose path matches a pattern.
/// A document is in when either says so.
#[derive(Debug, Clone, Default)]
pub struct Selector {
    /// Lowercase language names.
    languages: Vec<String>,
    /// Every language.
    all: bool,
    /// Patterns without a `/`, matched against the file name.
    names: Option<GlobSet>,
    /// Patterns with a `/`, matched against the whole path, written with `/`.
    paths: Option<GlobSet>,
    /// What the selector selects, in words.
    shown: String,
}

impl Selector {
    /// A selector for `languages` (compared ignoring case; `*` is every language) and `patterns`.
    ///
    /// # Errors
    ///
    /// A pattern that is not a valid glob, or a selector that selects nothing.
    pub fn new(languages: &[String], patterns: &[String]) -> Result<Self, String> {
        if languages.is_empty() && patterns.is_empty() {
            return Err("a selector needs a language or a pattern".to_owned());
        }
        let mut selector = Self {
            shown: languages
                .iter()
                .chain(patterns)
                .map(|text| text.trim())
                .collect::<Vec<_>>()
                .join(", "),
            ..Self::default()
        };
        for language in languages {
            let language = language.trim();
            if language.is_empty() {
                return Err("a language name must not be empty".to_owned());
            }
            if language == "*" {
                selector.all = true;
            } else {
                selector.languages.push(language.to_lowercase());
            }
        }
        let (mut names, mut paths) = (GlobSetBuilder::new(), GlobSetBuilder::new());
        let (mut has_names, mut has_paths) = (false, false);
        for pattern in patterns {
            let glob = glob(pattern)?;
            if pattern.contains('/') {
                paths.add(glob);
                has_paths = true;
            } else {
                names.add(glob);
                has_names = true;
            }
        }
        let build = |builder: GlobSetBuilder| builder.build().map_err(|error| error.to_string());
        if has_names {
            selector.names = Some(build(names)?);
        }
        if has_paths {
            selector.paths = Some(build(paths)?);
        }
        Ok(selector)
    }

    /// What the selector selects, as its languages and patterns written one after the other.
    pub fn describe(&self) -> &str {
        &self.shown
    }

    /// Whether a document in `language` at `path` is selected.
    pub fn matches(&self, language: Option<&str>, path: Option<&str>) -> bool {
        if self.all {
            return true;
        }
        if language.is_some_and(|language| {
            self.languages
                .iter()
                .any(|wanted| wanted.eq_ignore_ascii_case(language))
        }) {
            return true;
        }
        let Some(path) = path else {
            return false;
        };
        let path = path.replace('\\', "/");
        let name = path.rsplit('/').next().unwrap_or(&path);
        self.names
            .as_ref()
            .is_some_and(|names| names.is_match(name))
            || self
                .paths
                .as_ref()
                .is_some_and(|paths| paths.is_match(&path))
    }
}

fn glob(pattern: &str) -> Result<Glob, String> {
    GlobBuilder::new(pattern)
        .literal_separator(true)
        .build()
        .map_err(|error| format!("pattern `{pattern}` is not valid: {}", error.kind()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selector(languages: &[&str], patterns: &[&str]) -> Selector {
        let owned = |list: &[&str]| {
            list.iter()
                .map(|text| (*text).to_owned())
                .collect::<Vec<_>>()
        };
        Selector::new(&owned(languages), &owned(patterns)).unwrap()
    }

    #[test]
    fn a_language_is_compared_ignoring_case() {
        let markdown = selector(&["markdown"], &[]);
        assert!(markdown.matches(Some("Markdown"), None));
        assert!(!markdown.matches(Some("Rust"), Some("a.md")));
        assert!(!markdown.matches(None, None));
    }

    #[test]
    fn a_pattern_without_a_slash_matches_the_file_name() {
        let env = selector(&[], &[".env*", "*.toml"]);
        assert!(env.matches(None, Some("C:\\work\\app\\.env.local")));
        assert!(env.matches(None, Some("/work/app/Cargo.toml")));
        assert!(!env.matches(None, Some("/work/app/toml/readme.md")));
    }

    #[test]
    fn a_pattern_with_a_slash_matches_the_whole_path() {
        let docs = selector(&[], &["**/docs/*.md"]);
        assert!(docs.matches(None, Some("C:\\work\\app\\docs\\guide.md")));
        assert!(!docs.matches(None, Some("/work/app/docs/deep/guide.md")));
        assert!(!docs.matches(None, Some("/work/app/guide.md")));
    }

    #[test]
    fn either_a_language_or_a_pattern_selects() {
        let both = selector(&["rust"], &["Justfile"]);
        assert!(both.matches(Some("Rust"), Some("x.rs")));
        assert!(both.matches(None, Some("/repo/Justfile")));
        assert!(!both.matches(Some("Go"), Some("main.go")));
    }

    #[test]
    fn a_star_selects_every_language() {
        assert!(selector(&["*"], &[]).matches(Some("Anything"), None));
    }

    #[test]
    fn an_empty_or_broken_selector_is_refused() {
        assert!(Selector::new(&[], &[]).is_err());
        assert!(Selector::new(&[" ".to_owned()], &[]).is_err());
        let error = Selector::new(&[], &["[".to_owned()]).unwrap_err();
        assert!(error.contains("pattern `[`"), "{error}");
    }

    #[test]
    fn every_kind_has_a_distinct_bit_and_a_name() {
        let mut seen = 0;
        for kind in ProviderKind::ALL {
            assert_eq!(seen & kind.bit(), 0, "{kind:?}");
            seen |= kind.bit();
            assert_ne!(kind.name(), "");
            assert!(kind.deadline() >= Duration::from_millis(100));
        }
    }
}
