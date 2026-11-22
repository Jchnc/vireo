//! Operating system integration. Code that differs per platform lives here.

#![warn(missing_docs)]

use std::path::PathBuf;

/// Directory holding the user's Vireo configuration, such as themes.
///
/// `None` when the platform's home or configuration variable is unset.
pub fn config_dir() -> Option<PathBuf> {
    platform_config_dir()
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
