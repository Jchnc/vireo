//! Gives `vireo.exe` its icon and version information on Windows, and, for
//! release builds, makes it a window application instead of a console one.

use std::env;
use std::path::Path;

#[path = "build/resources.rs"]
mod resources;

use resources::VERSION_VAR;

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
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets the manifest directory");
    let resources_dir = Path::new(&manifest_dir).join("resources");
    resources::embed(
        &resources_dir.join("vireo.rc"),
        &resources_dir.join("vireo.ico"),
    );
    if env::var_os(GUI_VAR).is_some_and(|value| value == "1") {
        println!("cargo:rustc-link-arg-bins=/SUBSYSTEM:WINDOWS");
        println!("cargo:rustc-link-arg-bins=/ENTRY:mainCRTStartup");
    }
}
