//! Embeds the example extensions of `examples/extensions` in the program, as
//! the starters of the gallery, so that browsing is never empty offline.
//!
//! The files are the ones `vireo ext pack` ships: hidden entries, build
//! folders, packages and the manifest schema are left out.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const SKIPPED_FOLDERS: [&str; 2] = ["target", "node_modules"];
const SCHEMA_FILE: &str = "extension.schema.json";

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let examples = manifest_dir
        .join("..")
        .join("..")
        .join("examples")
        .join("extensions");
    println!("cargo:rerun-if-changed={}", examples.display());
    println!("cargo:rerun-if-changed=build.rs");

    let mut source = String::from("&[\n");
    let mut folders: Vec<PathBuf> = fs::read_dir(&examples)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.join("extension.toml").is_file())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    for folder in &folders {
        let mut files = Vec::new();
        collect(folder, Path::new(""), &mut files);
        files.sort();
        let name = folder.file_name().expect("a folder name").to_string_lossy();
        let _ = writeln!(source, "    Starter {{ folder: {name:?}, files: &[");
        for relative in &files {
            let absolute = folder.join(relative).canonicalize().expect("a file");
            println!("cargo:rerun-if-changed={}", absolute.display());
            let _ = writeln!(
                source,
                "        ({:?}, include_bytes!({:?})),",
                relative.to_string_lossy().replace('\\', "/"),
                absolute.to_string_lossy().trim_start_matches(r"\\?\"),
            );
        }
        source.push_str("    ] },\n");
    }
    source.push_str("]\n");
    let out =
        PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets it")).join("starters.rs");
    fs::write(out, source).expect("the build folder is writable");
}

fn collect(root: &Path, relative: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root.join(relative)) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = relative.join(&name);
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if kind.is_dir() {
            if !SKIPPED_FOLDERS.contains(&name.as_str()) {
                collect(root, &path, files);
            }
        } else if kind.is_file()
            && !name.to_ascii_lowercase().ends_with(".vireoext")
            && path != Path::new(SCHEMA_FILE)
        {
            files.push(path);
        }
    }
}
