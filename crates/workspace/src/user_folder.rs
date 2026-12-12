//! Where Vireo keeps the files that are the user's alone: the configuration folder, or, when the
//! system names none, a folder of this run that no one else can open.
//!
//! The shared temporary folder is no place for them: its names are the same for every user, so
//! another user of the machine can make the folder first, read what is written there and plant
//! files, or links, for the program to follow.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The configuration folder of the user, or a new private folder for this run when there is
/// none. What is kept in the second does not outlive the run.
pub(crate) fn user_folder() -> PathBuf {
    vireo_platform::config_dir().unwrap_or_else(for_this_run)
}

/// A new folder, in the temporary one, with a name of its own, that only the user can open. The
/// same for the whole run.
fn for_this_run() -> PathBuf {
    static FOLDER: OnceLock<PathBuf> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            let mut builder = tempfile::Builder::new();
            builder.prefix("vireo-");
            // A new folder is open to everyone to read unless told otherwise.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                builder.permissions(std::fs::Permissions::from_mode(0o700));
            }
            builder.tempdir().map_or_else(
                |_| std::env::temp_dir().join(format!("vireo-{}", std::process::id())),
                tempfile::TempDir::keep,
            )
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_of_a_run_is_new_and_the_same_each_time() {
        let folder = for_this_run();
        assert!(folder.is_dir());
        assert_eq!(for_this_run(), folder);
        assert_ne!(folder, std::env::temp_dir().join("vireo"));
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_of_a_run_is_the_users_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(for_this_run())
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
}
