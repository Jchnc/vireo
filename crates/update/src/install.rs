//! What kind of copy of Vireo is running, which decides how it updates.

use std::path::Path;

use crate::feed::AssetKind;

/// A file the portable build's zip carries, which tells a copy that it
/// may replace its own files.
pub const PORTABLE_MARKER: &str = "vireo.portable";

/// The program the installer leaves beside Vireo.
const UNINSTALLER: &str = "unins000.exe";

/// How this copy of Vireo came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// Set up by the installer, which updates it.
    Installed,
    /// Unpacked from the portable zip, whose files an update replaces.
    Portable,
    /// Built from the sources, or put together some other way: it hears of
    /// updates but leaves its files alone.
    Unmanaged,
}

impl Flavor {
    /// The flavor of the copy whose program is in `dir`.
    pub fn of_dir(dir: &Path) -> Self {
        if dir.join(UNINSTALLER).is_file() {
            Self::Installed
        } else if dir.join(PORTABLE_MARKER).is_file() {
            Self::Portable
        } else {
            Self::Unmanaged
        }
    }

    /// The flavor of the running program.
    pub fn current() -> Self {
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Self::of_dir))
            .unwrap_or(Self::Unmanaged)
    }

    /// The kind of file that updates this copy; `None` for a copy that
    /// does not update itself.
    pub fn asset_kind(self) -> Option<AssetKind> {
        match self {
            Self::Installed => Some(AssetKind::Installer),
            Self::Portable => Some(AssetKind::Portable),
            Self::Unmanaged => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_beside_the_program_tell_the_flavor() {
        let dir = tempfile::tempdir().expect("a folder");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Unmanaged);
        std::fs::write(dir.path().join(PORTABLE_MARKER), "").expect("a file");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Portable);
        std::fs::write(dir.path().join(UNINSTALLER), "").expect("a file");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Installed);
    }

    #[test]
    fn each_flavor_updates_from_its_own_kind_of_file() {
        assert_eq!(Flavor::Installed.asset_kind(), Some(AssetKind::Installer));
        assert_eq!(Flavor::Portable.asset_kind(), Some(AssetKind::Portable));
        assert_eq!(Flavor::Unmanaged.asset_kind(), None);
    }
}
