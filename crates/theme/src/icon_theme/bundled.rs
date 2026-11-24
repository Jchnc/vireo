//! The icon themes that come with Vireo.

use std::path::Path;

use super::svg::Files;
use crate::error::IconThemeError;

/// The theme in use until another is chosen.
pub(super) const DEFAULT: &str = "Vireo";

/// A theme compiled into the program: its JSON and the SVG files it names.
pub(super) struct BundledTheme {
    pub json: &'static str,
    pub svgs: &'static [(&'static str, &'static str)],
}

/// The bundled themes. A theme that extends another comes after it.
pub(super) const THEMES: &[BundledTheme] = &[
    BundledTheme {
        json: include_str!("../../icon-themes/vireo.json"),
        svgs: &[],
    },
    BundledTheme {
        json: include_str!("../../icon-themes/vireo-minimal.json"),
        svgs: &[],
    },
    BundledTheme {
        json: include_str!("../../icon-themes/vireo-vivid.json"),
        svgs: VIVID_SVGS,
    },
];

/// The glyphs of Vireo Vivid: one page with a motif in it for each kind of
/// file, one folder with or without a motif, each drawn on the same grid
/// with the same stroke. Named by the file in `icon-themes/vivid`.
macro_rules! vivid {
    ($($name:literal,)*) => {
        &[$((
            concat!("vivid/", $name, ".svg"),
            include_str!(concat!("../../icon-themes/vivid/", $name, ".svg")),
        ),)*]
    };
}

const VIVID_SVGS: &[(&str, &str)] = vivid![
    "file-audio",
    "file-blank",
    "file-book",
    "file-c",
    "file-code",
    "file-config",
    "file-container",
    "file-cpp",
    "file-csharp",
    "file-css",
    "file-db",
    "file-flask",
    "file-font",
    "file-gem",
    "file-git",
    "file-go",
    "file-hammer",
    "file-html",
    "file-image",
    "file-java",
    "file-js",
    "file-json",
    "file-key",
    "file-lock",
    "file-markdown",
    "file-package",
    "file-pdf",
    "file-python",
    "file-react",
    "file-rust",
    "file-scale",
    "file-sheet",
    "file-shell",
    "file-text",
    "file-ts",
    "file-users",
    "file-video",
    "file-zip",
    "folder-assets-open",
    "folder-assets",
    "folder-cache-open",
    "folder-cache",
    "folder-config-open",
    "folder-config",
    "folder-docs-open",
    "folder-docs",
    "folder-git-open",
    "folder-git",
    "folder-migrations-open",
    "folder-migrations",
    "folder-modules-open",
    "folder-modules",
    "folder-open",
    "folder-output-open",
    "folder-output",
    "folder-packages-open",
    "folder-packages",
    "folder-scripts-open",
    "folder-scripts",
    "folder-src-open",
    "folder-src",
    "folder-tests-open",
    "folder-tests",
    "folder-vendor-open",
    "folder-vendor",
    "folder",
];

/// The SVG files of a bundled theme, by the name its JSON uses.
pub(super) struct Bundled(pub &'static [(&'static str, &'static str)]);

impl Files for Bundled {
    fn read(&self, relative: &Path) -> Result<Vec<u8>, IconThemeError> {
        self.0
            .iter()
            .find(|(name, _)| Path::new(name) == relative)
            .map(|(_, content)| content.as_bytes().to_vec())
            .ok_or_else(|| {
                IconThemeError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("no bundled file {}", relative.display()),
                ))
            })
    }
}
