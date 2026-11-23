# Architecture

Vireo is a Cargo workspace of small crates arranged in four layers. Dependencies point downward only: a crate may depend on crates in its own layer or below, never above.

Crates live in `crates/` and are named `vireo-<name>`. `app` is the only binary. `xtask` holds maintenance tasks (`cargo xtask clean`).

## Layers

Existing crates: `app`, `workspace`, `editor-view`, `ui`, `extensions`, `git`, `language`, `lsp`, `markdown`, `project`, `remote`, `search`, `terminal`, `theme`, `editor-core`, `fs` and `platform`. The rest are planned and are created when their phase starts.

| Layer | Crates | Role |
| --- | --- | --- |
| App | `app` | Binary entry point; wires everything together. |
| UI | `ui`, `editor-view`, `workspace` | `ui` is the only crate that depends on GPUI and re-exports it; `editor-view`, `workspace` and the `app` wiring reach GPUI through `ui`. |
| Services | `extensions`, `git`, `language`, `lsp`, `markdown`, `project`, `search`, `remote`, `terminal`, `theme` | `language` detects languages and parses them incrementally with tree-sitter for highlighting. `lsp` runs language servers over JSON-RPC and converts positions; the editor view stays unaware of it and the workspace bridges the two. `markdown` parses Markdown with comrak into a small document model that the preview draws. `project` lists folders lazily, keeps the file index and watches for changes; `search` ranks paths for quick open and searches file contents. `remote` implements `Fs` over SSH/SFTP; remote files appear under a virtual root (`\\vireo-ssh\<host>` on Windows, `/vireo-ssh/<host>` elsewhere) so the rest of the interface keeps using ordinary paths. `terminal` runs shells in a pseudo console through alacritty's emulator and hands the UI a snapshot to draw; `git` reads repository status and diffs lines with gix and imara-diff, and stages, discards and commits through the `git` command line so hooks and user configuration apply. `extensions` hosts Luau and parses manifests. `theme` and `extensions` define the formats third parties write against. |
| Core | `editor-core`, `fs`, `platform` | `editor-core` is the rope-backed text buffer. `fs` defines the `Fs` trait and its local implementation. `platform` isolates OS-specific code behind `cfg` and traits. |

`platform` is the only crate allowed to use `unsafe`; the workspace denies `unsafe_code` everywhere else.

## Principles

- The core is independent of the UI and testable headless, without opening a window.
- Nothing heavy runs before the first frame. Grammars, language servers, git and extensions load afterwards.
- Code outside the UI layer never depends on GPUI, so a GPUI upgrade touches one layer.
- A trait is introduced when there are two implementations, such as local and remote `Fs`.
- Nothing outside `platform` assumes Windows.

## Performance budgets

Initial targets, to be recalibrated against measurements. A change that breaks a budget needs a justification in its commit message.

| Metric | Target |
| --- | --- |
| Cold start to first frame | < 150 ms |
| Key press to screen | <= 1 frame |
| Open a 1 GB file, first screen | < 300 ms |
| Scrolling a large file | No dropped frames at 120 Hz |
| Idle RAM, medium project | < 150 MB |

## Extensions

An extension is a folder with an `extension.toml` manifest and, when logic is needed, Luau scripts. Themes, file associations and language servers are declarative; commands and event handlers are Luau. Example extensions live in `examples/extensions` and are loaded by the test suite.

Each extension runs in its own Luau VM on its own thread, in Luau's sandbox with a time budget per call and a memory limit, activated on demand by its `activation` events. Scripts never touch GPUI: they call a small `vireo` API whose requests (messages, status bar items, edits, opening files) reach the workspace through a channel and are carried out on the UI thread. The manifest format and the API are documented in `crates/extensions/README.md`.
