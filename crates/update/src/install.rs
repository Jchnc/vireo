//! What kind of copy of Vireo is running, which decides how it updates.
//!
//! On Windows the files beside the program say it: the installer leaves an
//! uninstaller, the portable zip a marker. On Linux a copy says how it was
//! put there in `lib/vireo/packaged-by` under its prefix (`deb` for the
//! package, `archive` for what `install.sh` installs), and on macOS the
//! application bundle is the copy. A copy whose files the person running it
//! may not write is never changed behind their back: the package of a
//! system is installed by the system's own tools, after it asks for the
//! right to, and what cannot be is told to the person, with what to do.

use std::fs;
use std::path::{Path, PathBuf};

use crate::feed::AssetKind;
use crate::handoff;

/// A file the portable build's zip carries, which tells a copy that it
/// may replace its own files.
pub const PORTABLE_MARKER: &str = "vireo.portable";

/// The program the installer leaves beside Vireo.
const UNINSTALLER: &str = "unins000.exe";

/// The file that says on Linux how a copy was installed, in `lib/vireo`
/// under the prefix of the program, or beside a program that lives there.
pub const PACKAGED_BY: &str = "packaged-by";

/// What [`PACKAGED_BY`] holds for the `.deb`.
pub const PACKAGED_BY_DEB: &str = "deb";

/// What [`PACKAGED_BY`] holds for the archive that `install.sh` unpacks.
pub const PACKAGED_BY_ARCHIVE: &str = "archive";

/// How this copy of Vireo came to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// Set up by the installer, which updates it.
    Installed,
    /// Unpacked from the portable zip, whose files an update replaces.
    Portable,
    /// Put in place by the `install.sh` of the Linux archive, in a folder
    /// the person running it may write: an update replaces its program.
    Archive,
    /// An application bundle of macOS, in a folder the person running it
    /// may write: an update replaces the bundle.
    Bundle,
    /// The `.deb`'s copy, whose files belong to the system: an update is
    /// installed by the system's package tools, which ask for the right to
    /// (see [`handoff::privilege`]).
    Package,
    /// An application of macOS in a place Vireo cannot update: a folder that
    /// is not the person's, or the temporary one that the system runs an
    /// application from when it was opened straight from where it was
    /// downloaded (see [`is_translocated`]). Moving it once to the
    /// Applications folder is all it takes.
    Misplaced,
    /// A copy that cannot replace itself, such as one that the system's tools
    /// would have to install and that has none to ask with, or an archive
    /// that root put in `/usr/local`. An update of this kind of file is
    /// downloaded and checked, and then handed to the person to install.
    Manual(AssetKind),
    /// Built from the sources, or put together some other way: it hears of
    /// updates but leaves its files alone.
    Unmanaged,
}

impl Flavor {
    /// The flavor of the Windows copy whose program is in `dir`.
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
        let Ok(exe) = std::env::current_exe() else {
            return Self::Unmanaged;
        };
        if cfg!(windows) {
            exe.parent().map_or(Self::Unmanaged, Self::of_dir)
        } else if cfg!(target_os = "macos") {
            macos(&exe, is_writable)
        } else if cfg!(target_os = "linux") {
            linux(&exe, &Around::probe(&exe))
        } else {
            Self::Unmanaged
        }
    }

    /// The kind of file that updates this copy; `None` for a copy that
    /// does not update itself.
    pub fn asset_kind(self) -> Option<AssetKind> {
        match self {
            Self::Installed => Some(AssetKind::Installer),
            Self::Portable => Some(AssetKind::Portable),
            Self::Archive => Some(AssetKind::Archive),
            Self::Bundle => Some(AssetKind::Bundle),
            Self::Package => Some(AssetKind::Package),
            Self::Manual(kind) => Some(kind),
            Self::Misplaced | Self::Unmanaged => None,
        }
    }

    /// Whether Vireo itself puts the update in place, as opposed to handing
    /// it to the person.
    pub fn replaces_itself(self) -> bool {
        matches!(
            self,
            Self::Installed | Self::Portable | Self::Archive | Self::Bundle | Self::Package
        )
    }

    /// The folder an update of the copy whose program is `exe` leaves its
    /// unpacked files and backups in, for [`crate::clear_leftovers`] to
    /// clean up; `None` for a copy that does not swap its own files.
    pub fn swap_dir(self, exe: &Path) -> Option<PathBuf> {
        match self {
            Self::Portable | Self::Archive => exe.parent().map(Path::to_path_buf),
            Self::Bundle => bundle_of(exe)?.parent().map(Path::to_path_buf),
            Self::Installed
            | Self::Package
            | Self::Misplaced
            | Self::Manual(_)
            | Self::Unmanaged => None,
        }
    }
}

/// What the system says about a Linux copy, apart from where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Around {
    /// What [`PACKAGED_BY`] holds, if the copy has one.
    pub marker: Option<String>,
    /// Whether the folder of the program may be written, so that the
    /// program can be replaced.
    pub writable: bool,
    /// Whether the system keeps its programs with `dpkg`.
    pub dpkg: bool,
    /// Whether there is a way to ask for the right to install a package.
    pub privilege: bool,
}

impl Around {
    fn probe(exe: &Path) -> Self {
        Self {
            marker: marker_paths(exe)
                .iter()
                .find_map(|path| fs::read_to_string(path).ok())
                .map(|text| text.trim().to_owned()),
            writable: exe.parent().is_some_and(is_writable),
            dpkg: Path::new("/var/lib/dpkg/status").is_file(),
            privilege: handoff::privilege().is_some(),
        }
    }
}

/// Where the [`PACKAGED_BY`] file of the Linux program `exe` can be: beside
/// it, for a program kept in `lib/vireo` as the `.deb` does, or in the
/// `lib/vireo` of the prefix its `bin` folder is in.
pub(crate) fn marker_paths(exe: &Path) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let mut paths = vec![dir.join(PACKAGED_BY)];
    if let Some(prefix) = dir.parent() {
        paths.push(prefix.join("lib").join("vireo").join(PACKAGED_BY));
    }
    paths
}

/// The flavor of the Linux program `exe`.
///
/// What a copy says of itself decides first. One without a word is a
/// package of the system when it lies in its folders and the system has
/// `dpkg`, and else it was built or put there by somebody who looks after it.
pub(crate) fn linux(exe: &Path, around: &Around) -> Flavor {
    match around.marker.as_deref() {
        Some(PACKAGED_BY_DEB) => package(around),
        Some(PACKAGED_BY_ARCHIVE) if around.writable => Flavor::Archive,
        Some(PACKAGED_BY_ARCHIVE) => Flavor::Manual(AssetKind::Archive),
        None if around.dpkg && in_system_folders(exe) => package(around),
        // The package of another system, whose own tools update it, or no package at all.
        Some(_) | None => Flavor::Unmanaged,
    }
}

/// The flavor of a copy that a `.deb` installed.
fn package(around: &Around) -> Flavor {
    if around.privilege {
        Flavor::Package
    } else {
        Flavor::Manual(AssetKind::Package)
    }
}

/// Whether `exe` is in `/usr` but not in `/usr/local`, where what the person
/// installed themselves goes.
fn in_system_folders(exe: &Path) -> bool {
    exe.starts_with("/usr") && !exe.starts_with("/usr/local")
}

/// The flavor of the macOS program `exe`; `writable` says whether a folder
/// may be written.
pub(crate) fn macos(exe: &Path, writable: impl Fn(&Path) -> bool) -> Flavor {
    let Some(parent) = bundle_of(exe).and_then(|bundle| bundle.parent().map(Path::to_path_buf))
    else {
        return Flavor::Unmanaged;
    };
    if writable(&parent) && !is_translocated(exe) {
        Flavor::Bundle
    } else {
        Flavor::Misplaced
    }
}

/// Whether the system runs the application of `exe` from a temporary, read-only
/// copy: App Translocation does that for an application that was opened from
/// where it was downloaded, and never moved. Replacing it would change the copy
/// in the temporary folder and not the one the person has.
pub fn is_translocated(exe: &Path) -> bool {
    exe.components()
        .any(|part| part.as_os_str() == "AppTranslocation")
}

/// The application bundle that holds the program `exe`, as in
/// `Vireo.app/Contents/MacOS/vireo`.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let contents = exe.parent()?.parent()?;
    let bundle = contents.parent()?;
    let in_place = exe.parent()?.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app";
    in_place.then(|| bundle.to_path_buf())
}

/// Whether a file can be created and removed in `dir`, which is what
/// replacing something in it takes. Asking the folder is truer than reading
/// its permissions: it may be read-only as a whole, or allow only some.
pub(crate) fn is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".vireo-write-test-{}", std::process::id()));
    let made = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if made {
        let _ = fs::remove_file(&probe);
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_beside_the_program_tell_the_flavor() {
        let dir = tempfile::tempdir().expect("a folder");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Unmanaged);
        fs::write(dir.path().join(PORTABLE_MARKER), "").expect("a file");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Portable);
        fs::write(dir.path().join(UNINSTALLER), "").expect("a file");
        assert_eq!(Flavor::of_dir(dir.path()), Flavor::Installed);
    }

    #[test]
    fn each_flavor_updates_from_its_own_kind_of_file() {
        assert_eq!(Flavor::Installed.asset_kind(), Some(AssetKind::Installer));
        assert_eq!(Flavor::Portable.asset_kind(), Some(AssetKind::Portable));
        assert_eq!(Flavor::Archive.asset_kind(), Some(AssetKind::Archive));
        assert_eq!(Flavor::Bundle.asset_kind(), Some(AssetKind::Bundle));
        assert_eq!(Flavor::Package.asset_kind(), Some(AssetKind::Package));
        assert_eq!(
            Flavor::Manual(AssetKind::Package).asset_kind(),
            Some(AssetKind::Package)
        );
        assert_eq!(Flavor::Misplaced.asset_kind(), None);
        assert_eq!(Flavor::Unmanaged.asset_kind(), None);
    }

    #[test]
    fn only_some_copies_put_the_update_in_place_themselves() {
        for flavor in [
            Flavor::Installed,
            Flavor::Portable,
            Flavor::Archive,
            Flavor::Bundle,
            Flavor::Package,
        ] {
            assert!(flavor.replaces_itself(), "{flavor:?}");
        }
        for flavor in [
            Flavor::Manual(AssetKind::Package),
            Flavor::Misplaced,
            Flavor::Unmanaged,
        ] {
            assert!(!flavor.replaces_itself(), "{flavor:?}");
        }
    }

    fn around(marker: Option<&str>, writable: bool, dpkg: bool) -> Around {
        Around {
            marker: marker.map(str::to_owned),
            writable,
            dpkg,
            privilege: true,
        }
    }

    #[test]
    fn a_deb_is_known_by_its_marker_and_is_never_replaced_by_vireo() {
        let exe = Path::new("/usr/bin/vireo");
        // The marker wins over what the folder allows: root may write it.
        for writable in [false, true] {
            assert_eq!(
                linux(exe, &around(Some("deb"), writable, true)),
                Flavor::Package
            );
        }
    }

    #[test]
    fn a_deb_without_a_way_to_ask_for_rights_is_installed_by_hand() {
        let without = Around {
            privilege: false,
            ..around(Some("deb"), false, true)
        };
        assert_eq!(
            linux(Path::new("/usr/bin/vireo"), &without),
            Flavor::Manual(AssetKind::Package)
        );
    }

    #[test]
    fn a_deb_without_a_marker_is_known_by_its_folder_and_dpkg() {
        let package = Flavor::Package;
        let none = around(None, false, true);
        assert_eq!(linux(Path::new("/usr/bin/vireo"), &none), package);
        assert_eq!(linux(Path::new("/usr/lib/vireo/vireo"), &none), package);
        // What somebody put in /usr/local, in their home or in a build folder
        // is theirs.
        for exe in [
            "/usr/local/bin/vireo",
            "/home/ada/.local/bin/vireo",
            "/home/ada/vireo/target/release/vireo",
            "/opt/vireo/vireo",
        ] {
            assert_eq!(linux(Path::new(exe), &none), Flavor::Unmanaged, "{exe}");
        }
        // Without dpkg a program in /usr belongs to some other package manager.
        assert_eq!(
            linux(Path::new("/usr/bin/vireo"), &around(None, false, false)),
            Flavor::Unmanaged
        );
    }

    #[test]
    fn an_archive_install_replaces_itself_where_it_may_write() {
        let exe = Path::new("/home/ada/.local/bin/vireo");
        assert_eq!(
            linux(exe, &around(Some("archive"), true, false)),
            Flavor::Archive
        );
        // /usr/local, installed by root and run by somebody else.
        assert_eq!(
            linux(
                Path::new("/usr/local/bin/vireo"),
                &around(Some("archive"), false, true)
            ),
            Flavor::Manual(AssetKind::Archive)
        );
    }

    #[test]
    fn the_package_of_another_system_is_left_to_its_own_tools() {
        assert_eq!(
            linux(
                Path::new("/usr/bin/vireo"),
                &around(Some("pacman"), false, true)
            ),
            Flavor::Unmanaged
        );
    }

    #[test]
    fn the_marker_is_looked_for_beside_the_program_and_under_its_prefix() {
        assert_eq!(
            marker_paths(Path::new("/usr/bin/vireo")),
            [
                PathBuf::from("/usr/bin/packaged-by"),
                PathBuf::from("/usr/lib/vireo/packaged-by"),
            ]
        );
        assert_eq!(
            marker_paths(Path::new("/usr/lib/vireo/vireo"))[0],
            PathBuf::from("/usr/lib/vireo/packaged-by")
        );
    }

    #[test]
    fn the_marker_is_read_from_the_files_of_the_system() {
        let prefix = tempfile::tempdir().expect("a folder");
        let exe = prefix.path().join("bin").join("vireo");
        let lib = prefix.path().join("lib").join("vireo");
        fs::create_dir_all(&lib).expect("a folder");
        fs::write(lib.join(PACKAGED_BY), "archive\n").expect("a file");
        let around = Around::probe(&exe);
        assert_eq!(around.marker.as_deref(), Some("archive"));
        assert_eq!(linux(&exe, &around).asset_kind(), Some(AssetKind::Archive));
    }

    #[test]
    fn a_bundle_is_found_from_the_program_inside_it() {
        let exe = Path::new("/Applications/Vireo.app/Contents/MacOS/vireo");
        assert_eq!(
            bundle_of(exe),
            Some(PathBuf::from("/Applications/Vireo.app"))
        );
        for other in [
            "/Applications/Vireo/Contents/MacOS/vireo",
            "/Users/ada/vireo/target/release/vireo",
            "/Applications/Vireo.app/Contents/Other/vireo",
            "vireo",
        ] {
            assert_eq!(bundle_of(Path::new(other)), None, "{other}");
        }
    }

    #[test]
    fn a_bundle_replaces_itself_only_in_a_folder_that_may_be_written() {
        let exe = Path::new("/Applications/Vireo.app/Contents/MacOS/vireo");
        assert_eq!(macos(exe, |_| true), Flavor::Bundle);
        assert_eq!(
            macos(exe, |dir| dir != Path::new("/Applications")),
            Flavor::Misplaced
        );
        assert_eq!(
            macos(Path::new("/tmp/target/release/vireo"), |_| true),
            Flavor::Unmanaged
        );
    }

    #[test]
    fn an_application_run_from_a_translocated_copy_is_misplaced() {
        let exe = Path::new(
            "/private/var/folders/x/T/AppTranslocation/6B1D/d/Vireo.app/Contents/MacOS/vireo",
        );
        assert!(is_translocated(exe));
        // Writable or not, replacing the temporary copy would change nothing the person has.
        assert_eq!(macos(exe, |_| true), Flavor::Misplaced);
        assert!(!is_translocated(Path::new(
            "/Applications/Vireo.app/Contents/MacOS/vireo"
        )));
    }

    #[test]
    fn the_folder_an_update_leaves_files_in_depends_on_the_flavor() {
        let exe = Path::new("/Applications/Vireo.app/Contents/MacOS/vireo");
        assert_eq!(
            Flavor::Bundle.swap_dir(exe),
            Some(PathBuf::from("/Applications"))
        );
        assert_eq!(
            Flavor::Archive.swap_dir(Path::new("/home/ada/.local/bin/vireo")),
            Some(PathBuf::from("/home/ada/.local/bin"))
        );
        assert_eq!(Flavor::Misplaced.swap_dir(exe), None);
        assert_eq!(Flavor::Unmanaged.swap_dir(exe), None);
    }

    #[test]
    fn a_folder_is_writable_when_a_file_can_be_made_in_it() {
        let dir = tempfile::tempdir().expect("a folder");
        assert!(is_writable(dir.path()));
        assert!(!is_writable(&dir.path().join("missing")));
        // The test file does not stay behind.
        assert_eq!(fs::read_dir(dir.path()).expect("a folder").count(), 0);
    }
}
