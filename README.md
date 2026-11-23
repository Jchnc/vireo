# Vireo

Vireo is a fast, light desktop IDE written in Rust on top of GPUI. It targets Windows first, with macOS and Linux to follow. Remote work over SFTP is a first-class feature, and the editor is extensible through TOML manifests and Luau scripts.

## Status

Early development, Phase 8: a folder-based editor with syntax highlighting, language servers, remote folders over SSH and a live Markdown preview. Open a local folder or one on a remote host, browse it in a file tree, jump to any file with quick open, search local folders, and edit files in tabs with multiple cursors and IME input. Sixteen languages are highlighted with tree-sitter, and installed language servers provide errors, completion, hover and go to definition for local files. Markdown files can be previewed beside the editor, following the cursor. Extensions are planned.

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
| Connect to host | Ctrl+K Ctrl+R |
| Markdown preview | Ctrl+K V or Ctrl+Shift+V |
| Command palette | Ctrl+Shift+P or F1 |
| Go to line | Ctrl+G |
| Close all tabs | Ctrl+K Ctrl+W |
| Rename / delete in the file tree | F2 / Delete |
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

## Everyday use

- Every command is in the command palette (Ctrl+Shift+P), with its shortcut.
- The status bar items are clickable: the cursor position opens Go to Line, and the indentation, line ending and language can be changed from there.
- Right-click a tab to close others, close saved tabs, copy its path or reveal it in the file manager; Markdown tabs also offer the preview, which has a button in the tab bar.
- Right-click the file tree to create, rename and delete files and folders, which are edited in place.
- The welcome page lists recently opened folders.

## Remote folders

Connect to Host (Ctrl+K Ctrl+R) lists the hosts in `~/.ssh/config` and also accepts `user@host` or `user@host:port`. Vireo checks the host against `~/.ssh/known_hosts` and asks before trusting a new one; it refuses to connect when a known host presents a different key. It signs in with the SSH agent, then your key files (asking for a passphrase when needed), then a password, which it can keep in the system keychain. Files are read and written over SFTP; saves go through a temporary file so a dropped connection never truncates a file.

Not yet available for remote folders: project search, watching for outside changes, language servers, and `ProxyJump` hosts.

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
