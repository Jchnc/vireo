## What and why

<!-- What changes, and why it is needed. Link the issue if there is one. -->

## Checks

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace` (tests that need a tool of yours skip themselves when it is missing)
- [ ] Commits follow [Conventional Commits](../CONTRIBUTING.md#commits), one logical change each
- [ ] New behavior has tests; a changed setting, command or extension API is in the docs
- [ ] A change to the interface is checked in a dark and a light theme, and looks like the rest of Vireo
