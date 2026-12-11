//! Operating system integration. Code that differs per platform lives here.

#![warn(missing_docs)]

pub mod attention;
pub mod clock;
pub mod console;
pub mod diagnostics;
pub mod environment;
pub mod fonts;
pub mod frame;
pub mod instance;
pub mod launch;
pub mod open;
#[cfg(windows)]
mod pipe_peer;
pub mod priority;
pub mod private;
pub mod process;
pub mod shell_command;
pub mod usage;

use std::path::PathBuf;

/// Variable naming another configuration directory, for separate profiles
/// such as a development build that must not touch the everyday one.
pub const CONFIG_DIR_VAR: &str = "VIREO_CONFIG_DIR";

/// Directory holding the user's Vireo configuration, such as themes.
///
/// [`CONFIG_DIR_VAR`] overrides it when set to an absolute path. `None` when
/// the platform's home or configuration variable is unset.
pub fn config_dir() -> Option<PathBuf> {
    config_override(std::env::var_os(CONFIG_DIR_VAR)).or_else(platform_config_dir)
}

/// Whether the file systems of this platform, set up as they usually are, take `Src` and `src` for
/// one name: they do on Windows and macOS, and not on Linux. A volume can be set up the other way
/// (a case-sensitive one on a Mac), which the paths Vireo compares do not tell.
pub const PATHS_IGNORE_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// The user's home folder; `None` when the platform's variable for it is unset or empty.
pub fn home_dir() -> Option<PathBuf> {
    let variable = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(variable)
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

/// A TrueType file of a font the system has for plain text, for drawing text outside a window,
/// as an exported picture does. `None` when none of the usual ones is there.
pub fn system_font_file() -> Option<PathBuf> {
    let windows = std::env::var_os("WINDIR").map(|dir| PathBuf::from(dir).join("Fonts"));
    let folders = windows.into_iter().chain([
        PathBuf::from("/System/Library/Fonts/Supplemental"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu"),
        PathBuf::from("/usr/share/fonts/TTF"),
        PathBuf::from("/usr/share/fonts/dejavu"),
        PathBuf::from("/usr/share/fonts/truetype/liberation"),
        PathBuf::from("/usr/share/fonts/liberation"),
        PathBuf::from("/usr/share/fonts/truetype/noto"),
        PathBuf::from("/usr/share/fonts/noto"),
    ]);
    let names = [
        "segoeui.ttf",
        "arial.ttf",
        "Arial.ttf",
        "DejaVuSans.ttf",
        "LiberationSans-Regular.ttf",
        "NotoSans-Regular.ttf",
    ];
    folders
        .flat_map(|folder| names.map(|name| folder.join(name)))
        .find(|file| file.is_file())
}

/// The override directory, ignored unless it is an absolute path so a stray
/// relative value cannot scatter configuration across working directories.
fn config_override(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|dir| dir.is_absolute())
}

#[cfg(windows)]
fn platform_config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join("Vireo"))
}

#[cfg(target_os = "macos")]
fn platform_config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("Library/Application Support/Vireo"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn platform_config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|dir| dir.join("vireo"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_absolute_overrides_count() {
        let absolute = std::env::temp_dir().join("vireo-profile");
        assert_eq!(
            config_override(Some(absolute.clone().into_os_string())),
            Some(absolute)
        );
        assert_eq!(config_override(Some("relative/dir".into())), None);
        assert_eq!(config_override(None), None);
    }
}
