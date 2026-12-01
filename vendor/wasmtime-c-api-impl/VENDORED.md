# Vendored: wasmtime-c-api-impl 48.0.10

Unmodified apart from `build.rs`, which copies the headers and writes
`wasmtime/conf.h` itself instead of running `cmake -P cmake/install-headers.cmake`.
tree-sitter's `wasm` feature needs those headers, and this keeps CMake out of
the requirements for building Vireo. Drop the patch in the workspace
`Cargo.toml` once upstream's build script no longer needs CMake.
