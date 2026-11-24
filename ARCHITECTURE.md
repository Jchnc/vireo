# Architecture

Vireo is a Cargo workspace of small crates arranged in four layers. Dependencies point downward only: a crate may depend on crates in its own layer or below, never above.

Crates live in `crates/` and are named `vireo-<name>`. `app` is the only binary. `xtask` holds maintenance tasks (`cargo xtask clean`).

## Layers

Existing crates: `app`, `workspace`, `editor-view`, `ui`, `extensions`, `git`, `language`, `lsp`, `markdown`, `project`, `remote`, `search`, `terminal`, `theme`, `editor-core`, `fs` and `platform`. The rest are planned and are created when their phase starts.

| Layer | Crates | Role |
| --- | --- | --- |
| App | `app` | Binary entry point; wires everything together. |
| UI | `ui`, `editor-view`, `workspace` | `ui` is the only crate that depends on GPUI and re-exports it; `editor-view`, `workspace` and the `app` wiring reach GPUI through `ui`. |
| Services | `extensions`, `git`, `language`, `lsp`, `markdown`, `project`, `search`, `remote`, `terminal`, `theme` | `language` detects languages and parses them incrementally with tree-sitter for highlighting. `lsp` runs language servers over JSON-RPC and converts positions; the editor view stays unaware of it and the workspace bridges the two. `markdown` parses Markdown with comrak into a small document model that the preview draws. `project` lists folders lazily, keeps the file index and watches for changes; `search` ranks paths for quick open and searches file contents. `remote` implements `Fs` over SSH/SFTP; remote files appear under a virtual root (`\\vireo-ssh\<host>` on Windows, `/vireo-ssh/<host>` elsewhere) so the rest of the interface keeps using ordinary paths. `terminal` runs shells in a pseudo console through alacritty's emulator, hands the UI a snapshot to draw and the lines a command printed, once each, for the workspace to match against problems; `git` reads repository status and diffs lines with gix and imara-diff, and stages, discards and commits through the `git` command line so hooks and user configuration apply; it also reads the history in pages from one streaming `git log` and lays the commits out in lanes for the graph. `extensions` hosts Luau and parses manifests. `theme` and `extensions` define the formats third parties write against. |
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

Everything that can be measured without a window is, by benchmarks and timing tests that run through `cargo xtask bench` (see `CONTRIBUTING.md`). The figures below come from a release build on a Windows 11 development machine with a warm file cache; they show orders of magnitude and where the costs are, not guarantees. Text shaping, painting, window creation and the time to the first frame need a window and are not covered; run with `VIREO_LOG=debug` to see how long each startup step took and `ready in N ms` at info.

| Operation | Budget | Measured |
| --- | --- | --- |
| Type, delete, or undo at 1,000 cursors in 10 MB | one frame (8 ms) | 1.9, 2.2 and 1.9 ms |
| Paste 1 MB into 10 MB | one frame | 0.8 ms |
| Find in 10 MB, literal or regular expression | background | 12 and 5 ms, and 5 and 32 µs to start it on the UI thread |
| Follow 25k fold ranges through an edit | one frame | 3 µs, or 15 µs with 1,000 cursors |
| Follow 25k fold ranges through 1,000 line breaks | one frame | 0.31 ms |
| Follow 10k inlay hints through 1,000 edits | one frame | 0.35 ms |
| Highlights of one new row, Rust or JSON | one frame | 5 to 15 µs |
| Highlights of a whole viewport, 50k-line Rust or 5 MB JSON | not per frame | 0.17 to 0.9 ms |
| Parse 50k lines of Rust, in the background | background | 172 ms |
| Reparse after one character, 50k lines of Rust or 5 MB JSON, in the background | background | 39 and 20 ms |
| The same in 50k lines of Rust that sit in modules, in the background | background | 1.5 ms, where one flat list took 22 ms in the same run |
| Fold ranges of 50k lines of Rust, in the background | background | 83 ms |
| Rows of 200k wrapped lines, first time and after one edit | one frame after the first | 36 ms and 2 µs |
| The same after a line break | one frame | 1 ms |
| Queue the session, recent folders or view state for writing | one frame | 0.3 µs |
| Break a 400-column line into rows | one frame | 2 µs |
| Minimap blocks of the 300 lines in view, without the highlight query, in 100k or 1M lines | one frame | 0.23 ms in both |
| Keep the minimap's tiles through one character, or 1,000 on 1,000 lines | one frame | 3 µs and 0.26 ms |
| Keep them through a line break, with the 100k lines of a full cache dropped | one frame | 3.8 ms; at most 16k lines are kept, a sixth of that |
| Index 50k files | background | 24 ms |
| Update that index for 50 created files | background | 3 ms |
| Start watching 50k files | before the first frame | 0.4 ms |
| Rank 100k paths for quick open | 1 frame, off the UI thread | 1.4 to 4.6 ms |
| Search the text of 5k files | background | 4 to 73 ms |
| Git status of 10k files, 4k of them changed | background | 19 ms |
| First page of the commit graph (500 commits) of a history of 100k commits, without and with a commit-graph file | background | 0.6 s and 0.16 s |
| The other 99.5k commits, read, parsed and laid out in lanes in pages of 500 | background | 0.36 s in all, about 4 µs a commit |
| Load built-in themes and the settings | before the first frame | 0.13 ms and 1 µs |
| Theme schema, extensions in the examples folder | after the first frame | 0.2 and 0.6 ms |
| Read the first 256 KB of a file | first screen | 0.23 ms |
| Read a whole file, per 256 MB, in the background | background | 250 ms |

Syntax trees of files over 128 KB, fold ranges, the file index, quick open ranking, project searches, git status, the pages of the commit graph and their lane layout, large files and searches inside files over 256 KB are computed off the UI thread, which only applies their results. The session, the recent folders and the view state are written by one background thread, in order, through a temporary file; closing a window waits for it.

A reparse is incremental: the edit reaches the old tree, which is reused, and tree-sitter reports one changed range. What remains of its cost grows with the number of siblings of the edited node, since each of them is shifted and reduced again, not with the size of the file: a flat list of thousands of items costs as much as the file is long, the same code in modules a fraction of that. It happens in the background and the colors of the old tree follow the text meanwhile, so it is bounded rather than fixable here. Injected languages are only parsed again for hosts that have an injection query, which Rust has not.

## Extensions

An extension is a folder with an `extension.toml` manifest and, when logic is needed, Luau scripts. Themes, file associations and language servers are declarative; commands and event handlers are Luau. Example extensions live in `examples/extensions` and are loaded by the test suite.

Each extension runs in its own Luau VM on its own thread, in Luau's sandbox with a time budget per call and a memory limit, activated on demand by its `activation` events. Scripts never touch GPUI: they call a small `vireo` API whose requests (messages, status bar items, edits, opening files) reach the workspace through a channel and are carried out on the UI thread. The manifest format and the API are documented in `crates/extensions/README.md`.
