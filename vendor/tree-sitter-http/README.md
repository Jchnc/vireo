> Vendored into Vireo from tree-sitter-http 0.1.0 (MIT). The only change
> is the binding in `src/lib.rs`, which hands out a `LanguageFn` instead
> of a `tree_sitter::Language`, so that the crate does not depend on a
> release of `tree-sitter` of its own: it asked for 0.26, and the
> workspace parses with 0.27.

The grammar of `.http` and `.rest` files: requests separated by `###`,
their headers and bodies, `@name = value` variables and `{{name}}`
references.
