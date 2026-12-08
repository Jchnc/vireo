//! The tree-sitter grammar of Sass files in the indented syntax, as a [`LanguageFn`].

use tree_sitter_language::LanguageFn;

extern "C" {
    fn tree_sitter_sass() -> *const ();
}

/// The tree-sitter [`LanguageFn`] of this grammar.
pub const LANGUAGE: LanguageFn = unsafe { LanguageFn::from_raw(tree_sitter_sass) };
