//! `cargo xtask keygen <folder>`: makes the key pair that signs updates.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use vireo_update::KeyPair;
use vireo_update::signature::PUBLIC_KEY_VAR;

/// The file the private key is written to.
const PRIVATE_FILE: &str = "vireo-update.key";
const PUBLIC_FILE: &str = "vireo-update.pub";

/// Writes a new key pair into `folder`, which must lie outside `root`: a
/// private key committed to the repository would let anyone sign updates.
pub fn run(root: &Path, folder: Option<PathBuf>) -> Result<()> {
    let Some(folder) = folder else {
        bail!("usage: cargo xtask keygen <folder outside the repository>");
    };
    create_folder(&folder).with_context(|| format!("could not create {}", folder.display()))?;
    let folder = folder.canonicalize()?;
    if folder.starts_with(root.canonicalize()?) {
        bail!(
            "{} is inside the repository; keep the private key elsewhere",
            folder.display()
        );
    }
    let private = folder.join(PRIVATE_FILE);
    // `canonicalize` gives the verbatim form of a path on Windows, which reads badly.
    let shown = private.to_string_lossy().replace(r"\\?\", "");
    let keys = KeyPair::generate()?;
    let public = keys.public().to_hex();
    let mut file = match create_private(&private) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(
            "{} exists already; it is not overwritten",
            private.display()
        ),
        Err(error) => {
            return Err(error).with_context(|| format!("could not create {}", private.display()));
        }
    };
    file.write_all(format!("{}\n", keys.seed_hex()).as_bytes())?;
    fs::write(folder.join(PUBLIC_FILE), format!("{public}\n"))?;
    println!("private key: {shown} (keep it secret and backed up)");
    println!("public key:  {public}");
    println!("\nBuild a release with the public key compiled in:");
    println!("  $env:{PUBLIC_KEY_VAR} = \"{public}\"");
    println!("  cargo xtask dist --sign-key \"{shown}\"");
    Ok(())
}

/// Makes `folder`, and the folders above it that are missing, closed to other users where the
/// system has such a thing, since the private key goes in it.
fn create_folder(folder: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(folder)
    }
}

/// Creates the file for the private key, which only its owner can read. Nothing is made when
/// something is there already, a link included, so a link cannot take the key somewhere else.
fn create_private(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Reads the private key written by [`run`].
pub fn read_private(path: &Path) -> Result<KeyPair> {
    let text =
        fs::read_to_string(path).with_context(|| format!("could not read {}", path.display()))?;
    Ok(KeyPair::from_seed_hex(text.trim())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_pair_is_written_and_read_back() {
        let root = tempfile::tempdir().expect("a folder");
        let outside = tempfile::tempdir().expect("a folder");
        let folder = outside.path().join("keys");
        run(root.path(), Some(folder.clone())).expect("keys");
        let keys = read_private(&folder.join(PRIVATE_FILE)).expect("a key");
        let public = fs::read_to_string(folder.join(PUBLIC_FILE)).expect("a file");
        assert_eq!(keys.public().to_hex(), public.trim());
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_the_private_key() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("a folder");
        let outside = tempfile::tempdir().expect("a folder");
        let folder = outside.path().join("keys");
        run(root.path(), Some(folder.clone())).expect("keys");
        let mode = |path: &Path| fs::metadata(path).expect("a file").permissions().mode() & 0o777;
        assert_eq!(mode(&folder.join(PRIVATE_FILE)), 0o600);
        assert_eq!(mode(&folder), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_key_is_not_followed() {
        let root = tempfile::tempdir().expect("a folder");
        let outside = tempfile::tempdir().expect("a folder");
        let target = outside.path().join("target");
        std::os::unix::fs::symlink(&target, outside.path().join(PRIVATE_FILE)).expect("a link");
        assert!(run(root.path(), Some(outside.path().to_path_buf())).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn keys_are_neither_kept_in_the_repository_nor_overwritten() {
        let root = tempfile::tempdir().expect("a folder");
        assert!(run(root.path(), Some(root.path().join("keys"))).is_err());
        let outside = tempfile::tempdir().expect("a folder");
        run(root.path(), Some(outside.path().to_path_buf())).expect("keys");
        assert!(run(root.path(), Some(outside.path().to_path_buf())).is_err());
        assert!(run(root.path(), None).is_err());
    }
}
