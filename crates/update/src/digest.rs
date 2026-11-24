//! The SHA-256 digest of a file, which the feed gives and a download must match.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest as _, Sha256};

use crate::error::{Context as _, Result};
use crate::hex;

/// Size of the pieces a file is read and written in.
pub(crate) const CHUNK: usize = 64 * 1024;

/// The SHA-256 digest of the file at `path`, in hexadecimal.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).context(|| format!("could not read {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0_u8; CHUNK];
    loop {
        let read = file
            .read(&mut chunk)
            .context(|| format!("could not read {}", path.display()))?;
        if read == 0 {
            return Ok(hex::encode(&hasher.finalize()));
        }
        hasher.update(&chunk[..read]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_are_computed_in_pieces() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("file");
        let bytes = vec![b'a'; CHUNK * 2 + 17];
        std::fs::write(&path, &bytes).expect("a file");
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        assert_eq!(
            sha256_file(&path).expect("a digest"),
            hex::encode(&hasher.finalize())
        );
        assert!(sha256_file(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn the_digest_of_nothing_is_the_known_one() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("empty");
        std::fs::write(&path, "").expect("a file");
        assert_eq!(
            sha256_file(&path).expect("a digest"),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
