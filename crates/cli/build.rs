//! Gives the launcher, which is a console program, the icon and the version information of
//! Vireo on Windows.

use std::env;
use std::path::Path;

#[path = "../app/build/resources.rs"]
mod resources;

fn main() {
    println!("cargo:rerun-if-env-changed={}", resources::VERSION_VAR);
    println!("cargo:rerun-if-changed=resources/launcher.rc");
    println!("cargo:rerun-if-changed=../app/build/resources.rs");
    println!("cargo:rerun-if-changed=../app/resources/vireo.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").expect("cargo sets the manifest directory");
    let manifest_dir = Path::new(&manifest_dir);
    resources::embed(
        &manifest_dir.join("resources").join("launcher.rc"),
        &manifest_dir
            .join("..")
            .join("app")
            .join("resources")
            .join("vireo.ico"),
    );
}
