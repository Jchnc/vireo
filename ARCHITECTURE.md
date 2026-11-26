# Architecture

Vireo is a Cargo workspace of small crates arranged in four layers. Dependencies point downward only: a crate may depend on crates in its own layer or below, never above.

Crates live in `crates/` and are named `vireo-<name>`. `app` is the only binary. `xtask` holds maintenance and packaging tasks (`cargo xtask clean`, `bench`, `dist`, `icon`, `keygen`).

## Layers

Existing crates: `app`, `workspace`, `editor-view`, `ui`, `extensions`, `chirp`, `dap`, `explain`, `format`, `git`, `language`, `lsp`, `markdown`, `palette-tools`, `project`, `remote`, `scratchpad`, `search`, `terminal`, `theme`, `update`, `editor-core`, `fs`, `platform` and `webview`. The rest are planned and are created when their phase starts.

| Layer | Crates | Role |
| --- | --- | --- |
| App | `app` | Binary entry point; wires everything together. |
| UI | `ui`, `editor-view`, `workspace` | `ui` is the only crate that depends on GPUI and re-exports it; `editor-view`, `workspace` and the `app` wiring reach GPUI through `ui`. |
| Services | `chirp`, `dap`, `explain`, `extensions`, `format`, `git`, `language`, `lsp`, `markdown`, `palette-tools`, `project`, `scratchpad`, `search`, `remote`, `terminal`, `theme`, `update` | `chirp` is the HTTP client: it reads `.http` and `.rest` files (requests split by `###`, `@name = value` variables, `{{name}}` references, the dynamic values `{{$uuid}}`, `{{$timestamp}}` and `{{$randomInt}}`, and `< ./file` bodies), reads the environments of `http-client.env.json` and the private file beside it, writes a request as `.http` text and as a cURL command and reads a pasted command back, keeps saved requests as `.http` files in `.vireo/requests` and the history of what was sent, and sends: on a thread of its own, over `ureq`, with the redirects followed here (each hop is listed, a `POST` becomes a `GET` where the rules say so, and credentials stay with their site), the cookies of a session, timeouts, the proxy of the environment, cancellation, a cap on the body it keeps, and the pieces of a stream of server-sent events as they arrive. It never sends on its own: only `send` and `spawn`, called for a click or a key, do. `dap` runs debug adapters over the Debug Adapter Protocol: requests are futures, events a stream, and the adapters installed on the machine (`CodeLLDB`, `lldb-dap`, `debugpy`, `js-debug`) are found but never downloaded, and what an adapter asks of the editor (`startDebugging`, which opens another connection to it for a program it started, and `runInTerminal`) reaches the workspace as events that carry the way to answer them; it also holds the breakpoints and launch configurations as plain data. `format` formats files without a tool installed: XML and JSON (with comments) are written in the crate, JavaScript, TypeScript, CSS, HTML and Markdown go through Biome's formatters, YAML through `pretty_yaml` and TOML through `taplo`, and each result is parsed or compared again before it is handed back; it answers with the smallest edits that make it, grouped by the lines they touch so that a selection can take a part, reads the options a project keeps in `.prettierrc`, `biome.json` or `dprint.json`, and runs the `prettier` or `biome` of a project's `node_modules` on request; the workspace runs it on a background thread. `language` detects languages and parses them incrementally with tree-sitter for highlighting. `lsp` runs language servers over JSON-RPC and converts positions; the editor view stays unaware of it and the workspace bridges the two. `markdown` parses Markdown with comrak into a small document model that the preview draws. `palette-tools` holds what the command palette answers besides files and commands, Spotlight-style: a calculator with its own parser, generators of ids, passwords and text, and converters of text, colors and dates; each is a `PaletteTool` in a module of its own, a pure function of the typed text, the editor's selection, the clock and a source of random bytes, so it is tested without a window. `scratchpad` keeps the developer's own notes, todo lists, drawings and ideas as plain files, each belonging to the user or to a project: Markdown for notes and ideas, JSON for todo lists and drawings, in a folder per kind under `<config>/scratchpad` or `<project>/.vireo/scratchpad`, beside an `index.json` of pins and tags. Files are replaced atomically, an item that is removed moves to the scope's `.trash` folder, and a file that cannot be read is renamed aside rather than overwritten. It also holds the models of a todo list and of a drawing with its history, the smoothing of freehand strokes, a ranked search across everything and the export of a drawing to a PNG; the views, the debounced saves and the threads are the workspace's. `explain` finds what the tools on the machine say about a diagnostic's code, `rustc --explain` and `cargo clippy --explain` for Rust and a linked page or a web search for the rest, through a list of providers, and keeps their texts on disk; it waits for the tools, so the workspace asks it from a background thread. `project` lists folders lazily, keeps the file index and watches for changes; `search` ranks paths for quick open and searches file contents, of one folder or of several as one search (`MultiSearch`), with an in-memory trigram index that lets it skip the files that cannot match. `remote` implements `Fs` over SSH/SFTP; remote files appear under a virtual root (`\\vireo-ssh\<host>` on Windows, `/vireo-ssh/<host>` elsewhere) so the rest of the interface keeps using ordinary paths. It also runs programs on the host, with input and optionally on a pseudo-terminal, and provides what the services need to run there: a launcher for `lsp`, which translates the URIs of every message between the host's paths and the virtual ones, and a runner for `git`, which finds the repositories below a registered virtual root and reads them by running git on the host. A linked terminal in `terminal` shows such a program. `terminal` runs shells in a pseudo console through alacritty's emulator, hands the UI a snapshot to draw and the lines a command printed, once each, for the workspace to match against problems; `git` reads repository status and diffs lines with gix and imara-diff, and stages, discards and commits through the `git` command line so hooks and user configuration apply; it also reads the history in pages from one streaming `git log` and lays the commits out in lanes for the graph. `extensions` hosts Luau and parses manifests. `theme` and `extensions` define the formats third parties write against. `update` reads the JSON feed of releases, downloads a newer one with resume, checks its SHA-256 digest and its Ed25519 signature against a key compiled into the program, and applies it, by running the installer or by having a helper process swap the files of a portable copy; the workspace runs it on a background thread and shows the outcome (see the README). |
| Core | `editor-core`, `fs`, `platform`, `webview` | `editor-core` is the rope-backed text buffer. `fs` defines the `Fs` trait and its local implementation. `platform` isolates OS-specific code behind `cfg` and traits. `webview` is what the browser tab stands on: GPUI draws no web content, so the page is shown by Microsoft WebView2 in a child window of the interface's window, which follows a rectangle of the layout, is cut where menus, toasts, popups or the palette open over it (everything that opens over the interface reports what it covers: the popups of the component library through the positioner that places them, and other panels through `vireo_ui::overlay`), is replaced by a dimmed picture of itself while a dialog covers all of it, is resized at most a few dozen times a second while a frame is dragged, and is hidden while its tab is behind another; it keeps its cookies, cache and storage in a folder of its own inside the configuration folder, and a page gets no objects, messages, permissions or windows of the interface. Other platforms get a stub that reports the web view as unavailable, so the workspace builds the same everywhere. Next to the window code it holds the decisions of the browser as plain functions, tested without a window: what the address bar makes of typed text, where a link opens (`workbench.open_links`, `workbench.open_local_links`), how a phone, tablet, saved or custom size is laid out in the space there is and resized by hand, which local servers a terminal's output names or that listen, and which pages were visited lately. |

`platform` and the WebView2 module of `webview` are the only places allowed to use `unsafe`; the workspace denies `unsafe_code` everywhere else.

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
| Parse the stretch around a screen of a file of 12 MB, and its colors, Rust or JSON | one frame, when it moves | 2.9 and 3.8 ms, and 0.45 and 0.5 ms |
| Highlights of the first 4 KiB of the one line of 3 MB of minified JavaScript, and of all of it | one frame, and never | 1.1 ms and 0.89 s |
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
| Build the trigram index of 50k files, 118 MB of text, in the background | background | 1.4 s, about 51 MB of memory |
| Search 50k files for a literal that one has, one in twenty has, or a regex around such a literal, without the index | background | 1.3 s, 0.82 s and 0.76 s |
| The same searches with the index | background | 56, 69 and 33 ms |
| Search 50k files for a literal that every file has, or a regex with no literal, with or without the index | background | 21 ms (it stops at 10,000 results) and 0.72 s |
| Git status of 10k files, 4k of them changed | background | 19 ms |
| First page of the commit graph (500 commits) of a history of 100k commits, without and with a commit-graph file | background | 0.6 s and 0.16 s |
| The other 99.5k commits, read, parsed and laid out in lanes in pages of 500 | background | 0.36 s in all, about 4 µs a commit |
| Load built-in themes and the settings | before the first frame | 0.13 ms and 1 µs |
| Theme schema, extensions in the examples folder | after the first frame | 0.2 and 0.6 ms |
| Read the first 256 KB of a file | first screen | 0.23 ms |
| Read a whole file, per 256 MB, in the background | background | 250 ms |

A line longer than 2 KB is shaped only where the view is, with a margin of 256 columns on each side, as one row whose start is placed at a cell for each column before it; the rest of the line is taken to be as wide as its columns, so the cursor, selections and clicks work anywhere in a line of any length, to within the accuracy of that guess for text with tabs or wide characters before the part in view. A shaped row is dropped when an edit touches its line, or when the syntax tree colors its line differently (the tree reports the ranges that changed, and a document with injected languages reports none), and the rows below a line break are renumbered rather than shaped again; a frame after a key shapes the row that was typed in. A syntax tree takes about forty times the text, so files over 4 MiB are not parsed as a whole: the part of one that is looked at is parsed as a file of its own, a stretch of 8 KiB each side of the lines asked for (a line break where one is near, 256 KiB at most), which is kept while the text does not change and made again after an edit, and the colors of a string or a comment that opened before it start with the stretch. The trigram index is read and filed by threads, three at most, that follow the user: while a key, a click or a scroll was seen in the last second and a half and a window is in front they run at the lowest priority and pause a millisecond between two files, which leaves the processor to the window; otherwise they run at normal priority and do not pause.

Syntax trees of files over 128 KB, fold ranges, the file index, quick open ranking, project searches, git status, the pages of the commit graph and their lane layout, large files and searches inside files over 256 KB are computed off the UI thread, which only applies their results. The session, the recent folders and the view state are written by one background thread, in order, through a temporary file; closing a window waits for it.

The trigram index (`search::IndexHandle`) holds, for each text file under the folder, the sorted ids of the files that have each of its three-byte windows, as gaps in variable-length bytes (about one byte for each file and distinct trigram, so about half the size of the text it indexes), plus the size and modification time it read. It is built in the background once the file list is known, kept current from the file watcher for each changed path, and compacted once a quarter of it is dead; nothing is written to disk, since building it takes about as long as reading the files and a stale copy would have to be checked file by file anyway. The index never decides what a search finds: the search still walks the tree with the same ignore rules and matches with the same matcher, and the index only lets it skip opening a file that it read as it is now (same size and time, and not modified in the last two seconds, when timestamps cannot tell edits apart) and that lacks a trigram every match needs. A query that has no such trigram (`ab`, `\d+`), files over 1 MB, files with a byte order mark and files past the memory limit are scanned as before, and so is every search while the index is being built or refreshed. Files with a NUL byte are known to be binary and skipped. Text is folded before it is cut into trigrams (ASCII lowercased, and the Kelvin sign and the long s read as `k` and `s`, the only characters Unicode case folding equates with ASCII letters), so one index serves case-sensitive and insensitive searches; a regular expression is reduced from its parse tree to the literals every match must contain. The memory limit is `search.index_max_size_mb`; the figures above come from `cargo bench -p vireo-search --bench index`, which keeps its 50,000-file tree in the temporary folder.

The performance overlay (Developer: Toggle Performance Overlay) is a view that exists only while shown. It times a frame from `Workspace::render` to the last element it paints, matches each key with the frame that follows it, and reads the time the editors spent in layout and paint from `editor_view::probe`, a counter that adds up only while the overlay is on; hidden, the cost is one relaxed load per editor phase and one `Option` check per frame.

Started with `VIREO_PERF` set, a window shows the overlay from the start, and with `VIREO_LOG=debug` the overlay writes a `vireo::perf` line twice a second while the window draws: how many frames it drew, their median, 95th percentile and worst time, and the longest a key waited. A window that draws nothing writes nothing, so a quiet one is a silent log. It is how a run is measured without a hand on the window.

What the window costs is measured in a release build with the overlay's log, by driving a window of its own with the folders and files named below; the frames are the whole of `Workspace::render` to the last paint, as the overlay times them.

| In a window | Budget | Measured |
| --- | --- | --- |
| A frame while scrolling the preview of 3,000 sections, 15,000 blocks | one frame | 2.2 to 3.9 ms; drawing every block took 620 to 930 ms and 1 GB |
| A frame of the Source Control panel with 4,000 changes | one frame | 2.9 ms; the commit box's counts took 32 to 47 ms of each |
| A frame while scrolling the 264 keyboard shortcuts | one frame | 3.1 to 4.2 ms, where 24 to 54 ms were needed |
| The frame of a key in a file that is one line of 3 MB, at the start of the line and at its end | one frame | 2.8 and 13.6 ms median; it was 27 ms at the start, and the end could not be reached |
| A frame with the debug console taking 40,000 lines a second from a debuggee | one frame | 3.8 ms median, 16 ms at worst; it was 5.5 ms and 38 ms |
| Processor time of the first 25 s of a window on 50,000 files, the trigram index included | a few percent of a core | 1.7 s, never above 0.2 s in a second; it was 10.3 s, up to 1.4 s in a second |
| Memory of a Rust file of 7.6 MB | not a tree of 300 MB | 80 MB, colored from a stretch around the screen; a file of 3.9 MB is parsed and takes 230 MB |
| A frame scrolling, and typing in, 100k lines of Rust | one frame | 2.0 and 2.6 ms, 8.7 ms at worst |
| Processor time for a server's diagnostics, 4 in each of 1,500 files | background | 1.2 to 1.3 s; it was 6.5 to 8 s |
| A spinner in the status bar for 4 s | a few frames a second | 14 a second and 0.19 s of processor time; it was 160 and 1.0 s |
| Idle, nothing shown | none | 0.3 to 0.7% of a core, a frame for the cursor to blink |
| A frame for the cursor to blink, in a window with a file open and 35 rows in the explorer | a fraction of the frame | 1.2 ms median; it was 2.4 ms |
| A frame of a spinner in the status bar with the terminal showing the output of a task | a fraction of the frame | 1.4 ms median; it was 2.6 ms |

The title bar's content, the rail, the sidebar and the status bar, and the terminal, the list of problems and the debug console, are views that GPUI draws again only when they say they changed (`.cached()`); a frame that only blinks a cursor or turns a spinner reuses what they drew, where it laid out and painted the whole window. The four parts of the window that the workspace draws are `workspace::parts::Part` views that take their content from the workspace and are drawn again when it notifies, and the status bar also when what it shows of its editor (cursor, indentation, line ending, language) changes, which a blink or a scroll does not. A loop (`vireo_ui::motion::keep_looping`) asks the view that shows it for its next frame, not the whole window. The title bar itself, which the system asks where its drag region and buttons are, is not cached, since a reused view does not give those back.

The lines of the debug console that have the text of the filter are kept as the console grows: one more line is read, with the last one read before, and the list follows the lines that went from its start and came at its end, as it does without a filter; a filter that changes starts over. The items of a completion are made from the server's answer off the UI thread (7 ms for 5,000 in a release build), and ranked against what was typed on it (0.1 to 1.8 ms for the same). Reading the text of a hover, 8.7 KB of code, prose and a list, takes 0.9 ms.

A reparse is incremental: the edit reaches the old tree, which is reused, and tree-sitter reports one changed range. What remains of its cost grows with the number of siblings of the edited node, since each of them is shifted and reduced again, not with the size of the file: a flat list of thousands of items costs as much as the file is long, the same code in modules a fraction of that. It happens in the background and the colors of the old tree follow the text meanwhile, so it is bounded rather than fixable here. Injected languages are only parsed again for hosts that have an injection query, which Rust has not.

## Extensions

An extension is a folder with an `extension.toml` manifest and, when logic is needed, Luau scripts. Themes, file associations and language servers are declarative; commands and event handlers are Luau. Example extensions live in `examples/extensions` and are loaded by the test suite.

Each extension runs in its own Luau VM on its own thread, in Luau's sandbox with a time budget per call and a memory limit, activated on demand by its `activation` events. Scripts never touch GPUI: they call a small `vireo` API whose requests (messages, status bar items, edits, opening files) reach the workspace through a channel and are carried out on the UI thread. The manifest format and the API are documented in `crates/extensions/README.md`.
