> Vendored into Vireo from tree-sitter-less 1.0.0 (MIT),
> <https://github.com/jimliang/tree-sitter-less>, which extends the CSS grammar of
> tree-sitter-css 0.20. `grammar.js` and `src/scanner.c` were changed, and `src/parser.c`
> generated again with `tree-sitter generate` (0.27) from them with `tree-sitter-css@0.20.0`
> installed next to the grammar:
>
> - `~"..."` strings that Less passes on as they are, and `@media @variable`;
> - parameters and arguments of mixins that are separated by `;`, take several values each,
>   and are written alike in a call and in a definition, which is why a mixin can be defined
>   inside a rule;
> - guards (`when (default())`, `when (@mode = dark)`, `and`, `not`) on mixins and on rules,
>   which the scanner no longer takes for a tag that follows the selectors;
> - detached rulesets (`@frame: { ... };`) and calls of them (`@frame();`);
> - negated variables (`-@gap`) and `=` in comparisons.
>
> The binding in `src/lib.rs` hands out a `LanguageFn` instead of a `tree_sitter::Language`, so
> that the crate does not depend on a release of `tree-sitter` of its own.

The grammar of Less files: nested rules, `@variables`, mixins and their guards, `&:extend`,
`@{interpolation}` in selectors and names, and operations.
