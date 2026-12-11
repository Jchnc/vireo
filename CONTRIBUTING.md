# Contributing

## Setup

Install the toolchain pinned in `rust-toolchain.toml` (`rustup` does this on first use) and enable the repository hooks:

```sh
git config core.hooksPath .githooks
```

On Linux, install the libraries the README lists first, and build with `RUST_FONTCONFIG_DLOPEN=1` so that fontconfig is not linked. The Linux job of CI is required and the macOS job is not yet (see `.github/workflows/ci.yml`); a change that touches platform code should pass both. A change to macOS code can be checked from Windows or Linux with `cargo-zigbuild` (`cargo zigbuild` for `aarch64-apple-darwin` with a portable Zig): `check` and `clippy` work, but GPUI's build script compiles its Metal shaders only on a Mac, so a file it would write has to be created empty in the target folder first. Running anything needs a Mac, which is what the macOS job of CI is for.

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

- `main` is always green: every push to it and every pull request runs `.github/workflows/ci.yml` (format, clippy, tests and `cargo deny`).
- Work on `feat/<topic>`, `fix/<topic>` or `perf/<topic>`. Integrate with `git merge --ff-only` or squash; avoid needless merge commits.
- Versions follow SemVer and are marked with annotated tags (`v0.1.0`).
- `CHANGELOG.md` is written by hand, in the [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) style: say what a person using Vireo would notice, in plain sentences. Add a line under `[Unreleased]` with the change that earns it.
- A test that needs something only some machines have (a language server, a JDK, a real debug adapter, an SSH server) skips itself when it is missing, and is switched on by an environment variable named in the test. CI sets none of them.

## Releasing

A release is a tag. Pushing a tag `v<version>` runs `.github/workflows/release.yml`, which builds with `cargo xtask dist` on Windows, on Linux and on macOS (Apple silicon and Intel), and publishes a GitHub Release with the portable zip, the installer, the Linux archive `Vireo-<version>-x86_64-linux.tar.gz` and Debian package `Vireo-<version>-amd64.deb`, the macOS disk images and zips `Vireo-<version>-macos-arm64.dmg` and `.zip` and `-macos-x64.dmg` and `.zip`, the symbols zip (`vireo.pdb`, for reading crash logs), `SHA256SUMS.txt` (the sums of all of them) and, when signing is set up, the signed update feeds `feed-2.json`, one for the release, which lists the files of every system that was built, and `feed.json`, which lists the Windows files only (see "Never break an older copy's feed"). The text of the release is the message of the tag followed by the section of that version in `CHANGELOG.md`. Only a tag on `main` is released, and the workflow checks that the tag is annotated, that its version is the one in `[workspace.package]` of `Cargo.toml`, and that the changelog has a section for it.

### Once: the signing key

Updates are signed with an Ed25519 key. Make the pair on your own machine, in a folder outside the repository:

```sh
cargo xtask keygen <folder outside the repository>
```

It writes `vireo-update.key` (the private key) and `vireo-update.pub`, and prints the public key. Keep the private key secret and backed up: with it anyone can sign an update, and without it no installed copy can ever be updated to a release signed by another key.

The private key belongs in an environment, not among the repository's secrets: a secret of the repository can be read by a workflow on any branch that someone with write access pushes, and an environment can be limited to the runs that publish a release. In the repository's *Settings, Environments*, make an environment named `release`, under *Deployment branches and tags* choose *Selected branches and tags* and add the tag rule `v*`, and add *Required reviewers* if releases are to be approved by someone besides whoever pushes the tag. Then:

| Where | Kind | Name | Value |
| --- | --- | --- | --- |
| Environment `release` | Secret | `VIREO_UPDATE_SIGNING_KEY` | The text of `vireo-update.key` |
| *Settings, Secrets and variables, Actions* | Variable | `VIREO_UPDATE_PUBLIC_KEY` | The 64 hexadecimal digits of `vireo-update.pub` |

The workflow compiles the public key into the program and the address of `https://github.com/<owner>/<repository>/releases/latest/download/feed-2.json` as the feed it looks at. Each build (`cargo xtask dist`) only describes its files, with their digests, in `assets-<platform>.json`; a last job, `feed`, collects the descriptions of the builds that succeeded and signs the feeds for them with `cargo xtask feed`. A Linux or macOS build that failed is simply missing from the feed (the Windows build is the one the release needs). Only that job runs in the `release` environment and so holds the secret: it builds the tool first, and writes the secret to a temporary file for the one command and removes it after, and it never reaches the log. Without the variable the release is still published, without feeds, and the job summary says so: that copy of Vireo makes no update requests. With the variable but without the secret the feed job fails and the release is not published, so that no release goes out without the updates it promises. The pre-release tags (`v0.30.0-preview.1`) are marked as such on GitHub, so they are never the *latest* release the feed address follows.

### Each release

1. Set `version` in `[workspace.package]` of `Cargo.toml` (and run `cargo check` so `Cargo.lock` follows). It is the version of the crates; the program, the About dialog, the installer and the names of the files all carry the one of the tag.
2. In `CHANGELOG.md`, rename `[Unreleased]` to the version with the date, start a new empty `[Unreleased]` and add the comparison links at the bottom.
3. Commit and merge to `main`, and wait for CI to pass.
4. Tag it, with a one-line summary as the message, and push the tag:

   ```sh
   git tag -a v0.30.0 -m "v0.30.0: a short summary of the release"
   git push origin v0.30.0
   ```

5. Watch the *Release* run in the Actions tab. To try the whole pipeline first, tag a pre-release such as `v0.30.0-preview.1` (it needs its own `[0.30.0-preview.1]` section in the changelog) and delete the release and the tag afterwards.

A failed run can be started again from the Actions tab; it replaces what an earlier run published. To build a release by hand, `cargo xtask dist --version 0.30.0 --sign-key <vireo-update.key>` makes the same files under `target/dist` (see [Installing and updating](docs/user-guide.md#installing-and-updating)), and `cargo xtask changelog 0.30.0` prints the text of a release. To put the feed of a release built on several machines together by hand, collect their `assets-*.json` and run `cargo xtask feed --version 0.30.0 --sign-key <vireo-update.key> --assets-url <folder of the files> assets-*.json`.

### Never break an older copy's feed

Copies of Vireo that are installed cannot be changed, and each one asks one fixed address for updates. Whatever it reads there must stay readable by it for as long as such copies may exist, or they never hear of a release again and their users have to reinstall by hand.

- Vireo 0.29.0 reads `releases/latest/download/feed.json`, in layout 1, and **fails on any file of a kind it does not know** (it knows `installer` and `portable`). So `feed.json` lists the Windows files and nothing else, forever, and `cargo xtask feed` writes it from the same signed files as the feed of every system (`Feed::legacy`). Never add a kind, a platform's file or a layout change to it.
- Everything newer goes into `feed-2.json` (layout 2), which builds from 0.30.0 on look for. The reader ignores what it does not know, whether a field, a kind of file or a platform, so new fields and kinds can be added to layout 2 without a new file name: an older copy skips them.
- A change that an older reader cannot skip is a new layout and a **new file name** (`feed-3.json`), published beside the older ones, which keep being published.
- `xtask/src/feed/v0_29_0.rs` is a frozen copy of what 0.29.0 reads, and a test checks that the `feed.json` a release writes still parses with it. Never edit that module to make a test pass; change the feed instead. Add a module like it for each layout that is published, when its last build ships.
- The address of a feed, the file names of the assets it links and the way a signature is made over a file (`signature::message`) are part of the same promise.

### Testing updates

`.github/workflows/update-check.yml` proves that a copy updates itself, on Windows, Linux and macOS, for every way a person installs Vireo. It runs on demand (Actions, *Update check*), on pull requests that touch the update code, the packaging or the program, and from the release workflow before anything is published, so a release with a broken update path does not go out.

On each system the job makes a throwaway signing key, builds the program twice with `cargo xtask dist` (versions `0.99.0-test.1` and `0.99.0-test.2`, with the public half of the key and a feed address on the machine itself compiled in), and `.github/scripts/update-e2e.sh` does the rest: installs the older build the way a person does (the installer run silently, the portable zip unpacked, `apt install ./Vireo.deb`, `install.sh` into a folder of the user, the disk image mounted and `Vireo.app` copied out), serves the signed feed with a web server, and runs `vireo update`. It then asserts that `vireo --version` says the new version, that the settings and a file of the person's in the configuration folder are untouched, that no staged files or backups are left, that the new version starts (`--startup-time`) and that a second update finds nothing to do. Before the update it checks that a download with one byte changed, a truncated download and a feed whose signature is wrong are each refused with the old version and its files intact. The `.deb` is updated with `sudo` there (`VIREO_UPDATE_PRIVILEGE=sudo`), since a runner has no desktop to show the `pkexec` dialog on.

To try it by hand on Windows, give the installer an identity of its own so that it never touches a Vireo that is installed for real: `$env:VIREO_INSTALLER_TEST_ID = "mine"` before `cargo xtask dist` names it `Vireo test mine` with its own uninstall entry and Start menu shortcut, and `.github/scripts/update-e2e.sh windows-installer … ` with `E2E_INSTALL_DIR=<a folder in your temp>` installs it there with no tasks (no PATH change, no right-click menu).

### Checking the packages

Before anything is published, `.github/workflows/package-check.yml` installs each package on a runner of its system, the way a person does, and the release does not publish unless all of them pass. On Windows it runs the installer silently and looks for the program, the Start menu entry, the `vireo` command on the `PATH` of a new terminal (which must write `vireo --version` to a file and into a pipe and end with the exit codes of `vireo update`), the entry in Apps & features and the right-click menu, runs the installer again over the copy as an update does (the batch file of earlier releases must be replaced), then removes it and looks that nothing is left, and does the same with the portable zip. On Linux it installs the Debian package with `apt` on Ubuntu 22.04 and 24.04 (lintian and `desktop-file-validate` read it; the program must not need a library that is not installed), then the archive with `install.sh`, for one user and for everyone, and removes each. On macOS it opens the disk image (its window layout and background must be in it), copies the application to `/Applications`, verifies its signature and `Info.plist`, and starts it through the system. A first run with a fresh configuration folder is started and shown first, to keep a picture of the welcome that asks for a look; every other run starts with that answered. Each installed copy is then started on a small project (`packaging/check/project`): another launch hands it a file, a page for the browser tab (`vireo http://127.0.0.1:8123/index.html`) and the files of two example extensions, one of them a web page (`packaging/check/extensions/web-chart`), and a picture of the window is kept after each, with `sessions.log` and the log (the program logs to its standard output). On Linux the same is done under X11 (Xvfb) and under Wayland (a headless Sway). The run fails when the window never appears, the program ends, a `crash.log` is written, or the extension's web page does not draw and answer.

The scripts are `packaging/check/windows.ps1`, `linux.sh` and `macos.sh`; the pictures are the `package-check-*` artifacts of the run, which are the thing to look at after any change to how Vireo is packaged, started or draws its web views. Run it by hand from the Actions tab (*Package check*, *Run workflow*): it builds the packages itself, or checks those of an earlier run when given its id in `reuse-run`, which is quick to try a change to a script.

### Moving the update host

Updates are served from GitHub Releases today, and a single build-time address ties a copy of Vireo to that: `VIREO_UPDATE_FEED_URL`, which the release workflow compiles into every build. Every other link, to the files and to the release notes, is inside the signed `feed.json`, and a link without a scheme is relative to the feed's own address. (A person can also point their own copy elsewhere with the `update.feed_url` setting; the public key that signatures are checked against stays the one built in, so a feed anywhere can only offer files that the release key signed.) The workflow names both addresses in one place, the *Check the signing* step of the `tag` job, and the repository variables `VIREO_UPDATE_FEED_URL` and `VIREO_UPDATE_ASSETS_URL` override them, so moving the host needs no change to the workflow. To move, for example to GitHub Pages or a server of your own:

1. Put the files of the latest release and its `feed-2.json` and `feed.json` at the new place, so that the new address already answers with the release everybody has. Links in the feed that have no scheme point beside the feed, so the same files in the same layout work as they are; to link them somewhere else, write the feed again with `cargo xtask feed --assets-url <new folder> …` from the `assets-*.json` of that release.
2. Set the variable `VIREO_UPDATE_FEED_URL` to the new feed address (and `VIREO_UPDATE_ASSETS_URL` if the files move too), and publish **one last release on the old host**, as always: its builds look for updates at the new address, while its feed, still on the old host, is what the copies already installed read. They update to it, and from then on ask the new host.
3. Publish every later release's feeds and files to the new host (an upload step in the workflow's `publish` job). Leave the last feed on the old host for as long as copies may not have updated yet: a copy that has not installed that last release keeps asking the old address.

The key does not change across the move: a signature covers the version, the platform, the kind and the digest of a file, not where it is. Changing the key is a move of its own, which needs a release signed by the old key whose builds carry the new public key.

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

## UI components

Inputs and buttons come from `vireo_ui::form`. Do not style a component-library input, select, switch or button by hand in a panel; use the shared control, or extend it so every panel gets the change.

| Need | Component |
| --- | --- |
| One-line text | `TextField` (leading icon, trailing slot, error message) |
| Search with options | `SearchField` with `IconButton::toggled` options |
| Number | `NumberField` (steppers; the caller applies `NumberInputEvent::Step`) |
| Dropdown | `SelectField` |
| On/off | `Switch`; `CheckField` for a labelled box in a dense panel |
| Several lines | `TextArea` (`TextareaState::auto_grow(min, max)` sets how far it grows) |
| Text button | `Button` with `ButtonKind::{Primary, Secondary, Ghost, Danger}` |
| Icon button | `IconButton` (`.toggled`, `.tooltip`, `.shortcut`, `.disabled`) |

- Every field sits in one `FieldFrame`: height, radius, 1 px border, lighter border on hover, focus color while anything inside has the focus, error color when invalid, faded when disabled. A new kind of field builds on `FieldFrame` instead of drawing its own border.
- Pick the size with `FieldSize`: `Small` (24 px) in dense bars and panels, `Medium` (28 px) in forms and the sidebar, `Large` (32 px) for a prominent field. Buttons share the heights; use `IconButton::inside` in a field and `IconButton::row` in a list row.
- The components draw only. The caller keeps the state (`InputState`, `SelectState`, ...), subscribes to its events and owns focus, so key handling stays in the panel.
- Put a shortcut in a tooltip with `.shortcut("Alt+C")`, not in the label text, so it is drawn as muted text beside the label. A tooltip that only repeats the visible label of its button is left out.
- Menus and tips are placed by `vireo_ui::placement`, never by hand: below the trigger with a 4 px gap and the trigger's left edge (a tip centered), above it, or against its other edge, where the window ends first, and always inside the window. A menu is only as tall as the room there is, and scrolls its rows beyond that. A control that opens a menu or a tip must be measured with `measure::probe`, which lies exactly over it.
- An icon a component draws must be listed in `icon_assets!` in `crates/ui/src/assets.rs`; a test checks it.

### Waiting

What is shown while something loads comes from `vireo_ui::loading`. Never write plain "Loading…" text.

| Need | Component |
| --- | --- |
| A wait with no shape (connecting, a command running) | `Spinner`; `Button::busy` puts one in a button |
| A panel waiting, with a name for the wait | `Loading::new("Reading the history")` (no ellipsis) |
| A list or page whose shape is known | `SkeletonRows` (`Lead::Dot` for commits, `Lead::Icon` for files), or `Skeleton` blocks |
| A tree folder being listed | `Disclosure::Loading` in its `ListRow` |

All of them hold still when motion is reduced (`workbench.reduce_motion`, which follows the operating system by default); `Switch` does too.

### Motion

Everything that moves takes its time and curve from `vireo_ui::motion`, so that the interface moves in one way: `FAST` (120 ms) for a small change, such as a menu, a tip or a popup appearing, and `STANDARD` (180 ms) for a larger one, such as a dialog, a notice or a panel. What arrives eases out (`enter`) and what travels eases in and out (`travel`). A floating surface that appears is wrapped with `motion::appear`, and a piece of the window that is shown or hidden with `motion::fade_in`; both start part way, so that what appears is on screen and takes input from its first frame, and both hold still when motion is reduced. Do not write a duration or a curve in a component, and do not animate what a person is typing into or waiting on: a key or a click is never held back for an animation. Anything else that animates uses GPUI's `AnimationExt`, which follows the setting.

### Title bar

The title bar is a drag region, and on Windows the system keeps every press on it for itself. A control placed in it (a button, an arrow, a menu title) calls `.in_title_bar()` from `vireo_ui::title_bar::TitleBarControl`, or its clicks never arrive.

### Rows, tabs and status entries

Lists, tabs and status entries come from `vireo_ui::list`. Do not hand-roll a clickable row, a tab, a close button or a status bar entry in a panel; use these, or extend them so every panel gets the change.

| Need | Component |
| --- | --- |
| Row of a tree, results, changes, problems or a picker | `ListRow` (`.disclosure`, `.icon`, `.label`, `.detail`, `.trailing`, `.actions`, `.selected`, `.focused`) |
| Count at the end of a row or header | `CountBadge` |
| Header over a section of a sidebar view | `sidebar::SectionHeader` (`.open`, `.count`, `.actions`, `.on_toggle`) |
| What a sidebar view or section says when it has nothing in it | `sidebar::EmptyState` (icon, a short line, a hint, `LinkButton` actions) or, inside a list, `sidebar::EmptyNote` |
| The row of controls at the top of a sidebar view | `sidebar::toolbar()`, with `sidebar::FilterBar` for filters; primary actions go in it, not in a button as wide as the view |
| Editor, terminal or bottom panel tab | `TabItem` with `TabShape::{Bar, Chip, Underline}` |
| Status bar entry, or a small button with an icon and text in a toolbar | `StatusItem` (`.chip()` outside the bar) |
| Action or place listed on a page | `LinkRow` (`.keys` or `.detail`) |

- Rows are 24 px (`FieldSize::Small`, the default) or 28 px (`Medium`, pickers and settings) tall, with the theme's radius (6 px), `list_hover` under the pointer and `list_active` when selected. Give a list a 4 px gutter (`px_1`) so the tint does not touch its edge. `.focused(true)` rings the selected row while its list has the keyboard focus.
- `ListRow` and `TabItem` are elements: chain `on_click`, `on_mouse_down`, `tooltip` and `context_menu` on them as on a `div`. Set layout (`w_full`, margins) with the style calls, never colors, heights or radii.
- `.actions([...])` takes `IconButton`s (see `RowActions`) that show at the end of the row while the pointer is on it. They take their own room there, so the label and the detail are cut off before them and they never lie over the text; the trailing part gives way to them.
- Sidebar section headers are sentence case (`SectionHeader`), never upper case, in every view; the name of the view in the sidebar's header is too.
- With a `.detail(...)` the label keeps its width and the detail is cut off first; without one the label is. Put emphasis (weight, color, highlights) in the element passed to `.label(...)`.
- `TabItem::on_close` makes a tab closable: a close button on the selected tab and under the pointer, a dirty dot in its place with `.dirty(true)`, and a middle click. Handlers take `cx.listener` closures directly.
- `StatusItem` is quiet until it has an `on_click`, then it lights under the pointer. Use `.tooltip`, or `.tooltip_with_keys` for a shortcut drawn beside the label.
- The split commit button and the diff fold bars are drawn by hand because their colors come from the diff palette or a split control; keep other things out of them.

## Performance

Speed is part of the product, so a change to a hot path comes with numbers. Everything that needs no window can be measured:

```sh
cargo xtask bench              # every benchmark and timing report
cargo xtask bench language     # one crate, named without its vireo- prefix
cargo bench -p vireo-editor-core --bench io   # a gigabyte file; VIREO_BENCH_LARGE_MB lowers it
```

- Criterion benchmarks (`benches/`) cover the public API of `editor-core`, `language`, `format`, `project`, `search`, `git` and the startup steps of `app`.
- Code that is private to a crate, such as the frame logic of `editor-view`, has `#[ignore]` tests named `timing_*` that print their timings; `xtask bench` runs them in release mode, and `cargo test --release -p vireo-editor-view -- --ignored --nocapture timing` runs one crate's. They never run in `cargo test`.
- Files written between runs (the session, the recent folders, the view state) go through the one writer of `vireo-workspace`, never straight from the UI thread.
- `VIREO_LOG=debug` logs how long each startup step took and `VIREO_LOG=info` the time to the first frame.
- `VIREO_DEBUG_SCALE=1.25` makes a window act as if its screen were at 125 percent (any scale from 1 to 4), to check how it draws at a fractional scale without changing the settings of the system.
- Put before and after numbers in the body of a `perf` commit. Nothing blocking, such as file reads, scans or git, belongs on the UI thread, and nothing heavy before the first frame.

### Speed budgets

`cargo xtask perf` checks the budgets of [ARCHITECTURE.md](ARCHITECTURE.md#performance-budgets) on a release build and fails when one is exceeded by more than a tolerance (`--tolerance`, a factor of the budget, 1.25 unless said). It builds what it needs, takes the figures, prints each beside its budget, and writes them to `target/perf/perf.json`.

```sh
cargo xtask perf                       # everything; needs a display
cargo xtask perf --headless            # only what needs no window; what CI runs
cargo xtask perf --tolerance 1.1       # a stricter gate, before a release
cargo xtask perf --project ../tokio    # idle memory of another project (default: this one)
```

| Gate | Budget | How it is measured |
| --- | --- | --- |
| Cold start to first frame | 150 ms | Median of 15 launches of `vireo --startup-time`, after 2 that warm the caches |
| Key press to screen | one frame at 120 Hz, 8.33 ms | 120 keys typed in a large file through the window's own key dispatch; the 95th percentile of the time from each key to the end of its frame |
| Open a 1 GB file, first screen | 300 ms | From the open command to the first frame that draws the editor |
| Scrolling a large file | no frame over 8.33 ms | 600 frames of 4.5 lines each; the 99th percentile of the frame time |
| Idle memory, medium project | 150 MB | Private bytes of the process after the project is indexed and 3 seconds have passed, as a task manager lists them |
| Idle processor | 1 percent of a core | Over 6 seconds at rest |
| Headless: first screen, a key, steps before the first frame | as above | `vireo-perf`, which needs no window |

The window gates run the program itself in a window of its own, with an empty configuration folder and `--new-instance`, so they never touch the Vireo you use; each figure is the median of 3 runs (`--window-runs`). A run is driven from inside the program by `VIREO_PERF_RUN=<report.json>` (and `VIREO_PERF_FILE=<file>`), which `xtask` sets: after the first frame it waits for the project's index, takes the figures at rest with the performance overlay off, then opens the file, scrolls it and types in it with the overlay on, writes the report and quits. Frames are timed as the overlay times them, from the start of `Workspace::render` to the last paint, so what the screen's own presentation adds is not in them. The machine should be quiet: a build running beside it makes every figure worse, and a window that is covered or minimised is not drawn at all.

A figure over its budget but within the tolerance is reported and does not fail the run. CI runs the headless gates on each platform with a tolerance of 4, since a shared runner is slower and noisier than a development machine, and keeps `perf.json` as an artifact; those jobs are not part of the required `CI` check.

## Dependencies

Add a dependency only when the phase that needs it begins. Every dependency must pass `cargo deny check`; GPL and AGPL licenses are not allowed. Declare shared versions in `[workspace.dependencies]`.

## Disk hygiene

- Use the single workspace `target/` directory; do not create separate build directories.
- Run `cargo xtask clean` regularly to remove stale build artifacts.
- Do not commit binaries, screenshots or large fonts.
