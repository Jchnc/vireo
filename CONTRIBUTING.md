# Contributing

## Setup

Install the toolchain pinned in `rust-toolchain.toml` (`rustup` does this on first use) and enable the repository hooks:

```sh
git config core.hooksPath .githooks
```

The hooks run:

- `pre-commit`: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`.
- `commit-msg`: validates the Conventional Commits format and rejects `Co-authored-by` trailers.
- `pre-push`: `cargo test --workspace` and `cargo deny check`.

## Commits

Follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):

```
<type>(<scope>): <summary>

<optional body: what and why, not how; wrap at 72 columns>

<optional footer: BREAKING CHANGE: ..., Refs: ...>
```

- Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`, `style`.
- Scope: the affected crate (`editor-core`, `fs`, `remote`, ...) or `repo` for global changes.
- Summary: imperative mood, lowercase, no trailing period, at most 72 characters (aim for 50).
- One commit is one logical change. It builds and passes the tests. No "WIP" or "fix stuff" on `main`.
- No co-author or tool-attribution trailers.

Examples:

```
feat(editor-core): add rope-backed buffer with transactional undo
perf(editor-view): cache shaped glyphs per line
build(repo): pin rust toolchain to 1.99.1
```

## Branches and releases

- `main` is always green.
- Work on `feat/<topic>`, `fix/<topic>` or `perf/<topic>`. Integrate with `git merge --ff-only` or squash; avoid needless merge commits.
- Versions follow SemVer and are marked with annotated tags (`v0.1.0`).
- `CHANGELOG.md` will be generated from commit messages with `git-cliff` (planned).

## Code rules

- Comments explain why, never what. If code needs a comment to say what it does, rename or split it.
- Use `///` only on public API, with an example when it helps. Do not document the obvious.
- No dead code, no commented-out code, no debug prints. Use `tracing` for diagnostics.
- A `TODO` states the reason and the phase that resolves it, or it does not go in.
- No `unwrap()` outside tests. Use `expect("...")` only for a real invariant, with a message that explains it.
- No speculative abstractions. Add a trait when there are two implementations.
- Keep documentation short and direct.
- Workspace lints apply: `clippy::pedantic` with explicit exclusions, `unsafe_code` denied outside `platform`.
- Code, identifiers, comments, commits and UI text are in English.
- Anything that handles a click gets `.cursor_pointer()`; text inputs keep the I-beam and plain labels the arrow. Popups, menus and modals call `.occlude()` so clicks, hovers and the wheel never reach what they cover.

## Dependencies

Add a dependency only when the phase that needs it begins. Every dependency must pass `cargo deny check`; GPL and AGPL licenses are not allowed. Declare shared versions in `[workspace.dependencies]`.

## Disk hygiene

- Use the single workspace `target/` directory; do not create separate build directories.
- Run `cargo xtask clean` regularly to remove stale build artifacts.
- Do not commit binaries, screenshots or large fonts.
