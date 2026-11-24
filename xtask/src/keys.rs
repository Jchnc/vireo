//! `cargo xtask keygen <folder>`: makes the key pair that signs updates.

use std::fs;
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
    fs::create_dir_all(&folder)
        .with_context(|| format!("could not create {}", folder.display()))?;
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
    if private.exists() {
        bail!(
            "{} exists already; it is not overwritten",
            private.display()
        );
    }
    let keys = KeyPair::generate()?;
    let public = keys.public().to_hex();
    fs::write(&private, format!("{}\n", keys.seed_hex()))?;
    fs::write(folder.join(PUBLIC_FILE), format!("{public}\n"))?;
    println!("private key: {shown} (keep it secret and backed up)");
    println!("public key:  {public}");
    println!("\nBuild a release with the public key compiled in:");
    println!("  $env:{PUBLIC_KEY_VAR} = \"{public}\"");
    println!("  cargo xtask dist --sign-key \"{shown}\"");
    Ok(())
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
