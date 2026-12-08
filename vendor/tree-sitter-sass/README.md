> Vendored into Vireo from tree-sitter-sass (MIT), commit `fb280c4` of
> <https://github.com/bajrangCoder/tree-sitter-sass>. The only change is the binding in
> `src/lib.rs`, which hands out a `LanguageFn` instead of a `tree_sitter::Language`, so
> that the crate does not depend on a release of `tree-sitter` of its own.

The grammar of Sass files in the indented syntax (`.sass`): rules and properties nested by
their indentation, `$variables`, `=mixins` and `+includes`, `@use`, `@function`, control
flow and `#{interpolation}`.
