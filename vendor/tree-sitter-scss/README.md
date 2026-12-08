> Vendored into Vireo from tree-sitter-scss-modern 0.2.0 (MIT),
> <https://github.com/alfpricot/tree-sitter-scss-modern>, a maintained fork of
> tree-sitter-grammars/tree-sitter-scss that reads current SCSS: `@use` and `@forward` with
> their options, maps, `!default` and the other flags, `@at-root`, interpolation in values.
> It keeps the node names of the original. The only change is the binding in `src/lib.rs`, which
> hands out a `LanguageFn` instead of a `tree_sitter::Language`, so that the crate does not
> depend on a release of `tree-sitter` of its own.

The grammar of SCSS files: nested rules, `$variables`, maps, `@use`, `@mixin`, `@include`,
`@function`, control flow and `#{interpolation}`.
