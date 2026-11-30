> Vendored into Vireo from tree-sitter-luau 1.2.0 (MIT), whose parser
> read several things Luau accepts as errors. The changes, all in
> `grammar.js` and the scanner:
>
> - `typeof(expression)` is a type wherever a type may stand, as in
>   `local copy: typeof(value)`, not only as the whole of a type alias:
>   the new `typeof_type` node.
> - `@native`, `@checked` and `@deprecated` before a function, and the
>   list `@[native, checked]`: the new `function_attribute` node, on
>   `function` declarations and expressions, and on `local function` and
>   `const function`.
> - `read` and `write` before the name of a field of an object type, as in
>   `{ read id: number, write name: string }`: the new `access_modifier`
>   node. Both stay usable as the name of a field, as in `{ read: boolean }`.
> - A default for a parameter of a generic type, as in
>   `type Pair<A, B = string> = ...`.
> - The pack of a generic, `T...`, as a type: the new `generic_pack` node.
> - `const` declares a variable like `local`, as in `const limit = 10` and
>   `const function f() end`. It is a keyword only where a name or
>   `function` follows it; anywhere else it is a name, as Luau has it, so
>   `const = 1` and `const(x)` still parse. The scanner makes that choice
>   (`_const_keyword`).
>
> `queries/` is the upstream one and is not used by Vireo, which keeps its
> own. The `Cargo.toml` and the Rust binding are the upstream ones without
> the dev dependency on `tree-sitter`.
>
> To regenerate `src/` after changing `grammar.js`: `npm install`, then
> `npm run generate`. It needs the grammar of Lua that Luau extends, and
> `--abi 14` keeps the parser at the version the published crate has.

# tree-sitter-luau

A tree-sitter parser for [Luau](https://luau.org), the language of Roblox
and of Vireo's extensions.
