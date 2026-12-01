//! Installs the C headers where tree-sitter's WebAssembly store finds them.
//!
//! The upstream script runs `cmake -P cmake/install-headers.cmake`, which only
//! copies the headers and fills in `wasmtime/conf.h` from the enabled Cargo
//! features. Doing the same here keeps CMake out of the build requirements.

use std::{
    env,
    fs::{self, File},
    io::Write as _,
    path::Path,
};

/// Cargo features that have a define in `conf.h`, as `(feature, define)`.
const FEATURES: &[(&str, &str)] = &[
    ("ASYNC", "ASYNC"),
    ("PROFILING", "PROFILING"),
    ("CACHE", "CACHE"),
    ("PARALLEL_COMPILATION", "PARALLEL_COMPILATION"),
    ("WASI", "WASI"),
    ("WASI_HTTP", "WASI_HTTP"),
    ("LOGGING", "LOGGING"),
    ("DISABLE_LOGGING", "DISABLE_LOGGING"),
    ("COREDUMP", "COREDUMP"),
    ("ADDR2LINE", "ADDR2LINE"),
    ("DEMANGLE", "DEMANGLE"),
    ("THREADS", "THREADS"),
    ("GC", "GC"),
    ("GC_DRC", "GC_DRC"),
    ("GC_NULL", "GC_NULL"),
    ("CRANELIFT", "CRANELIFT"),
    ("WINCH", "WINCH"),
    ("DEBUG_BUILTINS", "DEBUG_BUILTINS"),
    ("WAT", "WAT"),
    ("POOLING_ALLOCATOR", "POOLING_ALLOCATOR"),
    ("COMPONENT_MODEL", "COMPONENT_MODEL"),
    ("COMPONENT_MODEL_ASYNC", "COMPONENT_MODEL_ASYNC"),
    ("PULLEY", "PULLEY"),
    ("ALL_ARCH", "ALL_ARCH"),
];

fn main() {
    println!("cargo:rerun-if-changed=include");
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let destination = Path::new(&out).join("include");
    copy_headers(Path::new("include"), &destination);
    write_conf(
        &Path::new("include").join("wasmtime").join("conf.h.in"),
        &destination.join("wasmtime").join("conf.h"),
    );
    println!("cargo:include={}", destination.display());
}

/// Copies every `.h` and `.hh` file below `from` to the same place below `to`.
fn copy_headers(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create the include folder");
    for entry in fs::read_dir(from).expect("read the include folder") {
        let path = entry.expect("read an include entry").path();
        let target = to.join(path.file_name().expect("entries have names"));
        if path.is_dir() {
            copy_headers(&path, &target);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("h" | "hh")
        ) {
            fs::copy(&path, &target).expect("copy a header");
        }
    }
}

/// Writes `conf.h`: each `#cmakedefine NAME` of the template becomes a
/// `#define` when the matching Cargo feature is on, and is dropped otherwise.
fn write_conf(template: &Path, target: &Path) {
    let template = fs::read_to_string(template).expect("read conf.h.in");
    let mut out = File::create(target).expect("create conf.h");
    for line in template.lines() {
        match line.strip_prefix("#cmakedefine ") {
            Some(name) => {
                let enabled = FEATURES.iter().any(|(feature, define)| {
                    name == format!("WASMTIME_FEATURE_{define}")
                        && env::var_os(format!("CARGO_FEATURE_{feature}")).is_some()
                });
                if enabled {
                    writeln!(out, "#define {name}").expect("write conf.h");
                }
            }
            None => writeln!(out, "{line}").expect("write conf.h"),
        }
    }
}
