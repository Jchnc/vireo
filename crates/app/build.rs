//! Gives `vireo.exe` its icon and version information on Windows, and, for
//! release builds, makes it a window application instead of a console one.

use std::env;
use std::fs;
use std::path::Path;

/// The version the build reports; set by `cargo xtask dist`.
const VERSION_VAR: &str = "VIREO_VERSION";
/// Set by `cargo xtask dist` to link the program as a window application.
const GUI_VAR: &str = "VIREO_GUI_SUBSYSTEM";

fn main() {
    println!("cargo:rerun-if-env-changed={VERSION_VAR}");
    println!("cargo:rerun-if-env-changed={GUI_VAR}");
    println!("cargo:rerun-if-changed=resources/vireo.rc");
    println!("cargo:rerun-if-changed=resources/vireo.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    embed_resources();
    if env::var_os(GUI_VAR).is_some_and(|value| value == "1") {
        println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
    }
}

/// Compiles the resource script with the version and the icon in place.
fn embed_resources() {
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets the manifest directory");
    let out_dir = env::var("OUT_DIR").expect("cargo sets the output directory");
    let version = env::var(VERSION_VAR)
        .or_else(|_| env::var("CARGO_PKG_VERSION"))
        .expect("cargo sets the package version");
    let icon = Path::new(&manifest_dir).join("resources").join("vireo.ico");
    let template = fs::read_to_string(Path::new(&manifest_dir).join("resources").join("vireo.rc"))
        .expect("the resource script is part of the crate");
    let script = template
        .replace("@ICON@", &icon.to_string_lossy().replace('\\', "/"))
        .replace("@NUMERIC@", &numeric_version(&version))
        .replace("@VERSION@", &version);
    let rc = Path::new(&out_dir).join("vireo.rc");
    fs::write(&rc, script).expect("the output directory is writable");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .expect("the resources compile; the Windows SDK provides rc.exe");
}

/// `1,2,3,0` for `1.2.3` and `1.2.3-preview.4`: the four numbers of a version resource.
fn numeric_version(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let mut parts: Vec<u32> = core
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect();
    parts.resize(4, 0);
    parts.truncate(4);
    parts
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}
