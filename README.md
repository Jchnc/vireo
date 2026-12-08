<div align="center">

<img src="crates/app/resources/icon.svg" alt="Vireo" width="112">

# Vireo

**A fast, native code editor written in Rust.**

GPU-rendered, extensible in Luau, and as comfortable on a remote host as on your own disk.

[![CI](https://img.shields.io/github/actions/workflow/status/Jchnc/vireo/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/Jchnc/vireo/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Jchnc/vireo?sort=semver&style=flat-square&label=release&color=3d6fe0)](https://github.com/Jchnc/vireo/releases/latest)
[![License](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-3d6fe0?style=flat-square)](#license)
[![Rust](https://img.shields.io/badge/rust-1.99-3d6fe0?style=flat-square&logo=rust&logoColor=white)](rust-toolchain.toml)
[![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-3d6fe0?style=flat-square)](#requirements)
[![Last commit](https://img.shields.io/github/last-commit/Jchnc/vireo?style=flat-square&color=3d6fe0)](https://github.com/Jchnc/vireo/commits/main)

[Highlights](#highlights) · [Getting started](#getting-started) · [Documentation](#documentation) · [Extensions](docs/extensions/README.md) · [Architecture](ARCHITECTURE.md)

<img src="docs/images/tour.gif" alt="Vireo with tab groups, a split editor and a request being sent, switching from Vireo Dark to Vireo Light and moving the tabs to the side" width="100%">

</div>

---

Vireo is a desktop editor built from scratch on [GPUI](https://www.gpui.rs). There is no browser engine underneath. Every frame is drawn by the GPU from native Rust, and nothing heavy runs before the first one: grammars, language servers, git and extensions all load after the window is up. Performance is measured, not assumed. The figures below come from release builds, and [ARCHITECTURE.md](ARCHITECTURE.md) has the full set.

| Measured in a release build | Result |
| --- | --- |
| Scrolling and typing in 100,000 lines of Rust | 2.0 to 2.6 ms per frame |
| Source Control panel with 4,000 changes | 2.9 ms per frame |
| Debug console receiving 40,000 lines per second | 3.8 ms median frame |
| Idle window | 0.3 to 0.7% of one core |

**Download** the installer or the portable zip for Windows, the `.deb` package (`sudo apt install ./Vireo-<version>-amd64.deb`) or the archive for Linux, or the disk image for macOS (Apple silicon or Intel), from [Releases](https://github.com/Jchnc/vireo/releases/latest), or [build it yourself](#getting-started).

> [!NOTE]
> Vireo runs on Windows 10 and 11, Linux (x86_64, X11 and Wayland) and macOS 11 and later (Apple silicon and Intel). Before a release is published, each of its packages is installed, started, updated and removed on a real machine of its system. On Linux the browser tab and the web pages of extensions need WebKitGTK 4.1, which the Debian package brings ([what differs](docs/user-guide.md#linux)). The macOS application is not notarized yet, so the first start goes through Open Anyway ([what differs](docs/user-guide.md#macos)).

## Highlights

### Built differently

- **Native and GPU-rendered.** Written in Rust on GPUI, with no Electron and no web view behind the editor. The core runs headless, so the editor, search, git and language layers are tested without opening a window.
- **Its own extension platform.** Extensions are written in [Luau](https://luau.org), a typed and sandboxed language. Each one runs in its own VM on its own thread, with a time budget per call and a memory limit. Extensions start only when something they listen for happens. Network, processes and file access outside the project need a permission you grant in plain words. Vireo does not run VS Code extensions; its API is designed for Vireo.
- **Remote without a server.** Open folders on any machine over plain SSH and SFTP, with jump hosts and saved connections. Language servers, git, tasks, terminals and search run on the host, while the rest of the editor works on ordinary paths.
- **Quiet by default.** Vireo makes no network request on its own. Update checks and the extension gallery stay off until you point them at a feed or a registry. Updates are verified with SHA-256 and an Ed25519 signature.

### Built in, nothing to install

- **Java and Kotlin debugging with only a JDK.** Vireo includes a debugger that speaks the JVM's own wire protocol (JDWP). It needs no language server and no plugin, and it builds Maven and Gradle projects before launching.
- **Formatting without a toolchain.** JavaScript, TypeScript, CSS, HTML, Markdown, JSON, XML, YAML, TOML and SQL are formatted in-process; PHP, Dart, Ruby, Swift, Python, Lua and shell scripts are formatted by the tool of the language when it is installed. Vireo reads a project's `.prettierrc`, `biome.json` or `dprint.json`, and can run the project's own `prettier` or `biome` on request.
- **An HTTP client in your repository.** Requests live in plain `.http` files you can review and commit. They support environments, variables, cookies, proxies, server-sent events and cURL import and export, with a searchable history.
- **A scratchpad.** Notes, todo lists and a whiteboard, kept as plain files per user or per project. They can link to a line of code and follow it through renames.
- **A palette that does more than commands.** Quick open and commands share the palette with a calculator, unit and color conversion, and generators for IDs, passwords and text.

### Everyday work, done well

- **Language intelligence.** Tree-sitter highlighting, folding and outlines for about thirty languages, plus any language server you have installed: completion with resolved documentation, quick fixes, rename, references, inlay hints and formatting.
- **Testing with no setup.** The Testing view finds your tests and runs them, one click to debug a single test. It supports Cargo, Vitest, Jest, Mocha, pytest, unittest, Go, .NET, JUnit through Maven and Gradle, PHPUnit and RSpec, and monorepos get one group per tool.
- **Debugging over DAP.** CodeLLDB, lldb-dap, debugpy and js-debug are used from your machine and never downloaded. Breakpoints can be conditional, counted or logpoints, and stepped sessions let you watch and edit values.
- **Search that scales.** An in-memory trigram index means a search over a large project opens only the files that can match. Results are exactly what a full scan would return.
- **A safety net beyond git.** Local history keeps a copy of a file before a save, a reload or a discard replaces it. A save never silently overwrites changes another program made on disk.
- **Git, terminals and tasks.** A commit graph, staging by line, blame and side-by-side diffs, plus a pseudo-console terminal and tasks whose errors land in the Problems panel.
- **Tabs that stay organized.** Named, colored tab groups that fold into a single capsule, split editors, and tabs along the top or in a list down the side, sized to fit their names, all the same width, or shrinking to make room.
- **Workspaces your way.** Several folders in one window, several windows at once, settings per folder and per language, and themes that reload live as you edit them.
- **Themes for both light and dark.** Vireo, GitHub, One, Catppuccin, Dracula and High Contrast, each covering the whole window and the syntax colors, with your own themes beside them.

<img src="docs/images/dark-and-light.png" alt="The same Vireo window in Vireo Dark and Vireo Light" width="100%">

## Extensions

Extensions range from a single command to complete tools: new languages with WebAssembly grammars, language features, sidebar views and full-page interfaces, custom editors, test providers, debug adapters, themes and more. Saving an extension under development reloads it immediately, and its mistakes appear in the Problems panel at their line.

```sh
vireo ext new acme.hello --template command   # scaffold an extension
vireo ext check                               # validate the manifest, scripts and commands
vireo ext pack                                # package it as a .vireoext
```

Extensions are published to registries you host yourself, as signed packages with updates and rollback. Start with the [extension docs](docs/extensions/README.md), or read the twelve complete [examples](examples/extensions).

## Getting started

### Requirements

- [Rust](https://rustup.rs). The toolchain pinned in `rust-toolchain.toml` is installed automatically.
- **Windows 10 or 11, x64**, with Visual Studio Build Tools and its **Desktop development with C++** workload.
- **Linux, x86_64**, on X11 or Wayland, with a GPU driver that has Vulkan or OpenGL 3.3 (Mesa is enough). To build, a C and C++ compiler, CMake, and the development files of the X client and keyboard libraries. On Debian and Ubuntu:

  ```sh
  sudo apt install build-essential cmake pkg-config libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libwayland-dev
  ```

  Set `RUST_FONTCONFIG_DLOPEN=1` when building so that fontconfig is loaded when Vireo runs, not linked; without it, also install `libfontconfig-dev`. To run, a font such as DejaVu or Noto and, for saved passwords, a Secret Service provider such as GNOME Keyring or KWallet.
- **macOS 11 or later**, on Apple silicon or Intel. To build, the Xcode command line tools (`xcode-select --install`) and, for GPUI's Metal shaders, the Metal toolchain that comes with Xcode (`xcodebuild -downloadComponent MetalToolchain` on the newest versions). Nothing else is needed to run: fonts and the keychain are the system's. Vireo is not signed with an Apple developer certificate, so the system asks you to allow it the first time ([how](docs/user-guide.md#macos)).

### Build and run

```sh
git clone https://github.com/Jchnc/vireo.git
cd vireo
cargo run --release -p vireo-app
```

Pass a file or folder to open it: `cargo run --release -p vireo-app -- path/to/project`. A release build started from a terminal frees it at once; add `--foreground` to keep its log in the terminal.

### Package

```sh
cargo xtask dist
```

On Windows this builds a portable zip and, when [Inno Setup 6](https://jrsoftware.org/isdl.php) is installed, a per-user installer that needs no administrator rights. See [Installing and updating](docs/user-guide.md#installing-and-updating) for the details.

On Linux it builds `Vireo-<version>-amd64.deb` and `Vireo-<version>-x86_64-linux.tar.gz`: the program, its licenses, a desktop entry, the icons and, in the archive, an `install.sh` that installs for you or for everyone and removes it again. On macOS it builds `Vireo-<version>-macos-arm64.dmg` and `.zip` (`-macos-x64` with `--target x86_64-apple-darwin`): `Vireo.app` with its icon and version, and a README that says how to open an application that is not notarized. [`cargo-about`](https://github.com/EmbarkStudios/cargo-about) must be installed on each system, as it writes the licenses of the dependencies.

## Documentation

| | |
| --- | --- |
| [User guide](docs/user-guide.md) | Every feature, shortcut and setting |
| [Extensions](docs/extensions/README.md) | Quick start, guide, cookbook and publishing |
| [Extension API reference](crates/extensions/README.md) | Every manifest key and function, with examples |
| [Architecture](ARCHITECTURE.md) | Crate layout, design principles and performance budgets |
| [Contributing](CONTRIBUTING.md) | Setup, commit conventions, code standards and how a release is made |
| [Changelog](CHANGELOG.md) | What changed in each version |

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/app` | The `vireo` executable |
| `crates/workspace` | Window, panels, views and the glue between services |
| `crates/editor-core`, `crates/editor-view` | Text model, multi-cursor editing and the editor element |
| `crates/language`, `crates/lsp`, `crates/dap`, `crates/jvm` | Tree-sitter languages, language servers and debuggers |
| `crates/extensions`, `crates/gallery` | Luau extension host, manifests and registries |
| `crates/remote`, `crates/fs`, `crates/project`, `crates/search` | SSH/SFTP, file systems, indexing and search |
| `crates/git`, `crates/terminal`, `crates/format`, `crates/chirp` | Git, terminal, formatters and the HTTP client |
| `vendor` | Third-party crates carried with local fixes |
| `xtask` | Benchmarks, packaging and maintenance commands |

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. It covers the hooks to enable, the commit conventions, and the checks every change passes: `cargo fmt`, `clippy` with warnings denied, and the full test suite.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
