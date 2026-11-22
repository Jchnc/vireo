# Vireo

Vireo is a fast, light desktop IDE written in Rust on top of GPUI. It targets Windows first, with macOS and Linux to follow. Remote work over SFTP is a first-class feature, and the editor is extensible through TOML manifests and Luau scripts.

## Status

Early development, Phase 2: the headless text buffer (undo history, multi-cursor selections, streaming file loading and atomic saves) on top of the themed application window. Text is not shown in the window yet. Everything beyond that, including the editor, remote files, language servers and extensions, is planned.

## Requirements

- The Rust toolchain pinned in `rust-toolchain.toml` (installed automatically by `rustup`).
- Windows: the MSVC build tools (Visual Studio Build Tools with the C++ workload).

## Build, run, test

```sh
cargo build --workspace
cargo run -p vireo-app
cargo test --workspace
```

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
