use std::path::{Component, Path, Prefix};

/// Whether `path` can name a place on another machine: a share (`\\host\share`) or one of the
/// device forms Windows hands to its network redirector (`\\.\UNC\host\share`,
/// `\\?\GLOBALROOT\Device\Mup\host\share`). Even looking such a path up connects to the host and
/// offers it the user's credentials, so callers refuse it before touching the disk. Only a drive
/// letter, plain or verbatim, is local. On other systems no path has a prefix and the answer is
/// no.
pub fn is_network_path(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn every_way_to_name_a_remote_host_is_a_network_path() {
        for path in [
            r"\\host\share\file.txt",
            r"//host/share/file.txt",
            r"\\?\UNC\host\share\file.txt",
            r"\\.\UNC\host\share\file.txt",
            r"\\?\GLOBALROOT\Device\Mup\host\share\file.txt",
            r"\\.\GLOBALROOT\Device\Mup\host\share\file.txt",
        ] {
            assert!(is_network_path(Path::new(path)), "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_is_not_a_network_path() {
        for path in [
            r"C:\project\file.txt",
            r"\\?\C:\project\file.txt",
            r"C:file",
        ] {
            assert!(!is_network_path(Path::new(path)), "{path}");
        }
        assert!(!is_network_path(Path::new("relative/file.txt")));
    }

    #[cfg(not(windows))]
    #[test]
    fn no_path_is_a_network_path_off_windows() {
        for path in [
            "/home/me/file.txt",
            "//host/share/file.txt",
            "relative/file.txt",
        ] {
            assert!(!is_network_path(Path::new(path)), "{path}");
        }
    }
}
