//! Finding the programs that packaging needs.

use std::env;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The newest copy of `tool` in the Windows SDK, such as `mt.exe`.
pub fn windows_sdk(tool: &str) -> Option<PathBuf> {
    let kits = env::var_os("ProgramFiles(x86)")
        .or_else(|| env::var_os("ProgramFiles"))
        .map(|dir| {
            PathBuf::from(dir)
                .join("Windows Kits")
                .join("10")
                .join("bin")
        })?;
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    newest_version_dir(&kits)
        .map(|dir| dir.join(arch).join(tool))
        .filter(|path| path.is_file())
        .or_else(|| on_path(tool))
}

/// The compiler of Inno Setup 6, if it is installed.
pub fn inno_setup() -> Option<PathBuf> {
    let homes = [
        env::var_os("LOCALAPPDATA").map(|dir| Path::new(&dir).join("Programs")),
        env::var_os("ProgramFiles(x86)").map(PathBuf::from),
        env::var_os("ProgramFiles").map(PathBuf::from),
    ];
    on_path("ISCC.exe").or_else(|| {
        homes
            .into_iter()
            .flatten()
            .map(|home| home.join("Inno Setup 6").join("ISCC.exe"))
            .find(|path| path.is_file())
    })
}

/// The program that lays out the window of a disk image, if it is installed (`pip install
/// dmgbuild`).
pub fn dmgbuild() -> Option<PathBuf> {
    on_path("dmgbuild")
}

/// Whether `cargo <name>` exists.
pub fn cargo_subcommand(name: &str) -> bool {
    Command::new("cargo")
        .args([name, "--help"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// The folder of `dir` whose name is the highest version, as the Windows
/// SDK names its folders (`10.0.26100.0`).
fn newest_version_dir(dir: &Path) -> Option<PathBuf> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let parts = name
                .split('.')
                .map(str::parse)
                .collect::<Result<Vec<u32>, _>>()
                .ok()?;
            Some((parts, entry.path()))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, path)| path)
}

fn on_path(program: &str) -> Option<PathBuf> {
    env::split_paths(&env::var_os("PATH")?)
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_version_folder_wins() {
        let dir = tempfile::tempdir().expect("a folder");
        for name in [
            "10.0.9.0",
            "10.0.26100.0",
            "10.0.17134.0",
            "x64",
            "notes.txt",
        ] {
            std::fs::create_dir_all(dir.path().join(name)).expect("a folder");
        }
        assert_eq!(
            newest_version_dir(dir.path()),
            Some(dir.path().join("10.0.26100.0"))
        );
        assert_eq!(newest_version_dir(&dir.path().join("missing")), None);
    }
}
