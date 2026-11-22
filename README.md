# Vireo

Vireo is a fast, light desktop IDE written in Rust on top of GPUI. It targets Windows first, with macOS and Linux to follow. Remote work over SFTP is a first-class feature, and the editor is extensible through TOML manifests and Luau scripts.

## Status

Early development, Phase 6: a folder-based editor with syntax highlighting and language servers. Open a folder to browse it in a file tree, jump to any file with quick open, search the whole folder, and edit files in tabs with multiple cursors and IME input. Sixteen languages are highlighted with tree-sitter. When a language server is installed (rust-analyzer, typescript-language-server, pyright, gopls, clangd and others), Vireo starts it on demand for errors and warnings, completion, hover documentation and go to definition. Remote files and extensions are planned.

## Requirements

- The Rust toolchain pinned in `rust-toolchain.toml` (installed automatically by `rustup`).
- Windows: the MSVC build tools (Visual Studio Build Tools with the C++ workload).

## Build, run, test

```sh
cargo build --workspace
cargo run -p vireo-app
cargo run --release -p vireo-app -- path/to/file.txt
cargo run --release -p vireo-app -- path/to/folder
cargo test --workspace
```

## Keyboard shortcuts

On macOS, Cmd replaces Ctrl.

| Action | Shortcut |
| --- | --- |
| New file / open file / open folder | Ctrl+N / Ctrl+O / Ctrl+K Ctrl+O |
| Save / save as | Ctrl+S / Ctrl+Shift+S |
| Go to file | Ctrl+P |
| Search in folder | Ctrl+Shift+F (Alt+C case, Alt+W word, Alt+R regex) |
| Explorer / toggle sidebar | Ctrl+Shift+E / Ctrl+B |
| Close tab / next / previous | Ctrl+W / Ctrl+Tab / Ctrl+Shift+Tab |
| Add cursor above / below | Ctrl+Alt+Up / Ctrl+Alt+Down |
| Select next occurrence | Ctrl+D |
| Move line up / down | Alt+Up / Alt+Down |
| Toggle comment | Ctrl+/ |
| Completion / go to definition | Ctrl+Space / F12 or Ctrl+click |

## Themes

Vireo ships Vireo Dark and Vireo Light and follows the system appearance. Custom themes are TOML files in the user theme directory:

- Windows: `%APPDATA%\Vireo\themes`
- macOS: `~/Library/Application Support/Vireo/themes`
- Linux: `$XDG_CONFIG_HOME/vireo/themes` or `~/.config/vireo/themes`

A theme can extend another and set only what it changes:

```toml
#:schema ./theme.schema.json

name = "My Theme"
extends = "Vireo Dark"

[colors]
accent = "#e6a15a"
```

Vireo writes `theme.schema.json` next to your themes so editors with TOML schema support validate and complete them. Saving a theme file applies it immediately.

## Disk maintenance

Build artifacts grow quickly. Reclaim space with:

```sh
cargo xtask clean
```

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md): workspace layout, principles and performance budgets.
- [CONTRIBUTING.md](CONTRIBUTING.md): commit conventions, code rules and dependency policy.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or conditions.
