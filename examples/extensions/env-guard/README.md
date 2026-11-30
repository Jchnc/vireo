# Env Guard

A language tool for `.env` files, written entirely as providers. It shows how an extension can
do what a language server does, next to it and in the same places.

| What you see | Provider |
| --- | --- |
| Underlines and entries in Problems for duplicate keys, lowercase keys, values with spaces and no quotes, `${REFERENCES}` to keys the file does not set, lines that are not `KEY=value`, trailing spaces | `vireo.diagnostics` |
| Quick fixes in the lightbulb and on Ctrl+. for each of them; "Wrap the value in quotes", "Remove the quotes" and "Comment out this line" on any line | `register_code_actions` |
| Format Document: `KEY=value` without spaces around the `=`, no trailing spaces, one blank line at most, a line break at the end | `register_formatter` |
| `${` lists the keys the file sets; at the start of a line, the keys most projects set, with a value to start from | `register_completion` |
| Hover on a key says what it is for and how often it is used; on a `${REFERENCE}`, where it is set and to what (secrets are hidden) | `register_hover` |
| F12 on a `${REFERENCE}` goes to the key; Find References lists every use | `register_definition`, `register_references` |
| ` → value` after each `${REFERENCE}` | `register_inlay_hints` |
| `2 uses` after a key that others refer to; a click lists them | `register_code_lens` |
| Outline, breadcrumbs and Go to Symbol: the `## Heading` sections and their keys; the sections fold | `register_symbols`, `register_folding` |
| After `PORT=`, the ghost text `3000`; Tab writes it | `register_inline_completion` |
| `port`, `dburl`, `section` and `loglevel` in completion | `[[snippets]]` |

## Try it

Open any file named `.env` or `.env.local`, and paste:

```
## Server
PORT = 3000
host=0.0.0.0
GREETING=hello world
PORT=4000
URL=http://${HOST}:${PORT}
```

## How it is built

- `init.luau` registers the providers and the lint that fills the diagnostics.
- `parse.luau` reads the file once per question; the others work on what it returns.
- `lint.luau` is the diagnostics and their fixes, `format.luau` the formatter, `known.luau` the
  keys it knows.
- Providers return values, which is the shortest way to answer. A provider that has to wait for
  something (a network call, a question to the person) calls `vireo.await` and returns after,
  or calls the `reply` it is given.
- The lint is the only thing that runs by itself: when a file opens, is saved or its text settles
  (300 ms after typing pauses). Every other provider is asked when its answer is needed, for the
  document as it was then, with a deadline.

The extension starts when a `Dotenv` file is opened, and costs nothing before.
