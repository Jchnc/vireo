//! Compiles a Windows resource script with the version and the icon in place. The build scripts
//! of the program and of the console launcher both include it.

use std::env;
use std::fs;
use std::path::Path;

/// The version the build reports; set by `cargo xtask dist`.
pub const VERSION_VAR: &str = "VIREO_VERSION";

/// Fills in the `@ICON@`, `@NUMERIC@` and `@VERSION@` placeholders of the script at `template`
/// and compiles it into the program that is being built.
pub fn embed(template: &Path, icon: &Path) {
    let out_dir = env::var("OUT_DIR").expect("cargo sets the output directory");
    let version = env::var(VERSION_VAR)
        .or_else(|_| env::var("CARGO_PKG_VERSION"))
        .expect("cargo sets the package version");
    let script = fs::read_to_string(template)
        .expect("the resource script is part of the crate")
        .replace("@ICON@", &icon.to_string_lossy().replace('\\', "/"))
        .replace("@NUMERIC@", &numeric_version(&version))
        .replace("@VERSION@", &version);
    let rc = Path::new(&out_dir).join(template.file_name().expect("a script has a name"));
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
