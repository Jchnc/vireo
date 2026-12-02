//! Names that stay the same from one run, and one release, to the next.
//!
//! The standard library's hashers may change between releases, which would
//! orphan every copy already kept, so the keys of files and the checks for
//! equal content come from FNV-1a, whose result is fixed.

const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
const PRIME: u128 = (1 << 88) + 0x13b;

/// The 128-bit FNV-1a hash of `bytes`, as 32 hex digits.
pub(super) fn digest(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(OFFSET, |hash, byte| {
        (hash ^ u128::from(*byte)).wrapping_mul(PRIME)
    });
    format!("{hash:032x}")
}

/// The folder name of a file's copies: a digest of where the file lives.
///
/// Spellings of one path that name the same file on the platform give the
/// same key: both slashes on Windows, and any case where file names have none
/// ([`vireo_platform::PATHS_IGNORE_CASE`]).
pub(super) fn file_key(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    if vireo_platform::PATHS_IGNORE_CASE {
        digest(normalized.to_lowercase().as_bytes())
    } else {
        digest(normalized.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests_are_the_published_fnv_values() {
        // Offset basis for the empty input, and the reference value for "a".
        assert_eq!(digest(b""), "6c62272e07bb014262b821756295c58d");
        assert_eq!(digest(b"a"), "d228cb696f1a8caf78912b704e4a8964");
    }

    #[test]
    fn digests_tell_content_apart() {
        assert_ne!(digest(b"one"), digest(b"two"));
        assert_eq!(digest(b"same"), digest(b"same"));
        assert_eq!(digest(b"anything").len(), 32);
    }

    #[test]
    fn a_key_ignores_the_direction_of_slashes() {
        assert_eq!(file_key("src/lib.rs"), file_key("src\\lib.rs"));
        assert_ne!(file_key("src/lib.rs"), file_key("src/main.rs"));
    }

    #[test]
    fn a_key_ignores_case_only_where_paths_do() {
        let same = file_key("Src/Lib.rs") == file_key("src/lib.rs");
        assert_eq!(same, vireo_platform::PATHS_IGNORE_CASE);
    }
}
