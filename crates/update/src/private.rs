//! Folders that only the person running Vireo may use.
//!
//! What an update downloads and the helper that applies it are trusted as
//! soon as they are checked, so the folders that hold them must not be ones
//! that another user of the machine can write to. A folder that is made in
//! the shared temporary folder of a Unix machine, under a name anyone can
//! guess, could be made first by someone else.

use std::fs;
use std::path::{Path, PathBuf};

use crate::error::{Context as _, Error, Result};

/// Where the folder named `name` is: in the cache of the person on Linux, and
/// in the temporary folder elsewhere, which Windows and macOS keep apart for
/// each person.
pub(crate) fn user_dir(name: &str) -> PathBuf {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|home| !home.is_empty())
                    .map(|home| PathBuf::from(home).join(".cache"))
            });
        match cache {
            Some(cache) => cache.join("vireo").join(name),
            // Without a home the shared folder is all there is; the name
            // carries the user so that the folder is checked, not trusted.
            None => std::env::temp_dir().join(format!(
                "vireo-{name}-{}",
                rustix::process::geteuid().as_raw()
            )),
        }
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        std::env::temp_dir().join(format!("vireo-{name}"))
    }
}

/// Makes `dir`, and the folders above it that are missing, and makes sure
/// that `dir` is the person's own: a folder, not a link to one, that belongs
/// to them and that no one else can enter. A folder that someone else made
/// there is an error, not something to use.
pub(crate) fn make_private_dir(dir: &Path) -> Result<()> {
    create(dir).context(|| format!("could not create {}", dir.display()))?;
    check(dir)
}

#[cfg(unix)]
fn create(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

#[cfg(not(unix))]
fn create(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)
}

#[cfg(unix)]
fn check(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let refused = |why: &str| Error::Unsupported(format!("{} {why}", dir.display()));
    let meta = fs::symlink_metadata(dir).context(|| format!("could not read {}", dir.display()))?;
    if !meta.is_dir() {
        return Err(refused("is not a folder of its own"));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(refused("belongs to someone else"));
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .context(|| format!("could not restrict {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn check(dir: &Path) -> Result<()> {
    if fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        Ok(())
    } else {
        Err(Error::Unsupported(format!(
            "{} is not a folder of its own",
            dir.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_is_made_for_the_person_alone() {
        let root = tempfile::tempdir().expect("a folder");
        let dir = root.path().join("a").join("b");
        make_private_dir(&dir).expect("a folder");
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(&dir).expect("a folder").permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_others_could_enter_is_closed() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("a folder");
        let dir = root.path().join("open");
        fs::create_dir(&dir).expect("a folder");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).expect("a mode");
        make_private_dir(&dir).expect("a folder");
        let mode = fs::metadata(&dir).expect("a folder").permissions().mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_folder_is_refused() {
        let root = tempfile::tempdir().expect("a folder");
        let elsewhere = root.path().join("elsewhere");
        fs::create_dir(&elsewhere).expect("a folder");
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&elsewhere, &link).expect("a link");
        assert!(matches!(
            make_private_dir(&link),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn a_file_in_place_of_the_folder_is_refused() {
        let root = tempfile::tempdir().expect("a folder");
        let file = root.path().join("file");
        fs::write(&file, "x").expect("a file");
        assert!(make_private_dir(&file).is_err());
    }
}
