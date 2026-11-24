//! Trigrams: the three-byte windows a text index is made of.
//!
//! Text is folded before it is cut into windows, so one index serves every
//! search: ASCII letters are lowercased, and the two non-ASCII characters
//! that Unicode case folding equates with ASCII letters (the Kelvin sign
//! with `k`, the long s with `s`) are replaced by them. Whatever a
//! case-insensitive match can differ in is gone from the folded text, and a
//! case-sensitive match can only be narrowed down by it, never missed.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Three folded bytes, packed big-endian.
pub(crate) type Trigram = u32;

/// Number of distinct trigrams: three bytes.
const TRIGRAM_SPACE: usize = 1 << 24;

/// Packs three bytes into a trigram.
pub(crate) fn pack(a: u8, b: u8, c: u8) -> Trigram {
    u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c)
}

/// Feeds `emit` the folded form of `bytes`.
pub(crate) fn fold(bytes: &[u8], mut emit: impl FnMut(u8)) {
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        match (byte, bytes.get(at), bytes.get(at + 1)) {
            // U+212A KELVIN SIGN folds to `k`.
            (0xE2, Some(0x84), Some(0xAA)) => {
                at += 2;
                emit(b'k');
            }
            // U+017F LATIN SMALL LETTER LONG S folds to `s`.
            (0xC5, Some(0xBF), _) => {
                at += 1;
                emit(b's');
            }
            _ => emit(byte.to_ascii_lowercase()),
        }
    }
}

/// The folded form of `bytes`.
pub(crate) fn folded(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    fold(bytes, |byte| out.push(byte));
    out
}

/// The trigrams of already folded text, in order of appearance and with
/// repeats.
pub(crate) fn trigrams_of(folded: &[u8]) -> impl Iterator<Item = Trigram> + '_ {
    folded
        .windows(3)
        .map(|window| pack(window[0], window[1], window[2]))
}

/// Whether a window can be looked up: windows with a line break are not
/// indexed, since no match spans lines.
pub(crate) fn is_indexed(trigram: Trigram) -> bool {
    trigram.to_be_bytes()[1..].iter().all(|&byte| byte != b'\n')
}

/// What reading a file for the index found.
pub(crate) enum Extraction {
    /// Text, with the distinct trigrams it contains.
    Text(Vec<Trigram>),
    /// A NUL byte somewhere: searches never report such a file.
    Binary,
    /// Text a search may decode before looking at it, such as UTF-16 with a
    /// byte order mark, which bytes alone cannot vouch for.
    Opaque,
}

/// Cuts files into their distinct trigrams, reusing one scratch table.
pub(crate) struct Extractor {
    // One bit per trigram, set while the file being read has it.
    seen: Vec<u64>,
}

impl Extractor {
    pub(crate) fn new() -> Self {
        Self {
            seen: vec![0; TRIGRAM_SPACE / 64],
        }
    }

    pub(crate) fn extract(&mut self, content: &[u8]) -> Extraction {
        // The searcher sniffs byte order marks and decodes UTF-16 itself.
        if content.starts_with(&[0xFF, 0xFE]) || content.starts_with(&[0xFE, 0xFF]) {
            return Extraction::Opaque;
        }
        if content.contains(&0) {
            return Extraction::Binary;
        }
        let mut found = Vec::new();
        let mut window = [0_u8; 3];
        let mut filled = 0_usize;
        fold(content, |byte| {
            window = [window[1], window[2], byte];
            filled += 1;
            if filled < 3 {
                return;
            }
            let trigram = pack(window[0], window[1], window[2]);
            if !is_indexed(trigram) {
                return;
            }
            let (word, bit) = (trigram as usize / 64, 1_u64 << (trigram % 64));
            if self.seen[word] & bit == 0 {
                self.seen[word] |= bit;
                found.push(trigram);
            }
        });
        // Clearing what was set is much cheaper than clearing the table.
        for &trigram in &found {
            self.seen[trigram as usize / 64] = 0;
        }
        found.shrink_to_fit();
        Extraction::Text(found)
    }
}

/// The ascending ids of the files that have one trigram, as the gaps between
/// them in variable-length bytes. Ids only ever arrive in increasing order,
/// which keeps appending to the end cheap.
#[derive(Debug, Default)]
pub(crate) struct Postings {
    bytes: Vec<u8>,
    last: u32,
    len: u32,
}

impl Postings {
    /// Appends `id`, which must be greater than every id so far.
    pub(crate) fn push(&mut self, id: u32) {
        debug_assert!(self.len == 0 || id > self.last);
        let mut gap = id - self.last;
        loop {
            let low = u8::try_from(gap & 0x7F).unwrap_or_default();
            gap >>= 7;
            if gap == 0 {
                self.bytes.push(low);
                break;
            }
            self.bytes.push(low | 0x80);
        }
        self.last = id;
        self.len += 1;
    }

    pub(crate) fn len(&self) -> usize {
        self.len as usize
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn iter(&self) -> PostingIter<'_> {
        PostingIter {
            bytes: &self.bytes,
            at: 0,
            id: 0,
        }
    }

    /// Bytes held, spare capacity included.
    pub(crate) fn heap_bytes(&self) -> usize {
        self.bytes.capacity()
    }

    pub(crate) fn shrink(&mut self) {
        self.bytes.shrink_to_fit();
    }
}

/// Walks a [`Postings`] list in ascending order.
pub(crate) struct PostingIter<'a> {
    bytes: &'a [u8],
    at: usize,
    id: u32,
}

impl Iterator for PostingIter<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let mut gap = 0_u32;
        let mut shift = 0;
        loop {
            let byte = *self.bytes.get(self.at)?;
            self.at += 1;
            gap |= u32::from(byte & 0x7F) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        self.id += gap;
        Some(self.id)
    }
}

/// Spreads trigrams, which are small and dense, over a hash table's buckets.
#[derive(Default)]
pub(crate) struct TrigramHasher(u64);

impl Hasher for TrigramHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.0 = u64::from(value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// A map from trigrams to their lists.
pub(crate) type PostingMap = HashMap<Trigram, Postings, BuildHasherDefault<TrigramHasher>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn text(extraction: Extraction) -> Vec<Trigram> {
        let Extraction::Text(mut found) = extraction else {
            panic!("expected text");
        };
        found.sort_unstable();
        found
    }

    #[test]
    fn folding_lowercases_ascii_and_the_two_odd_characters() {
        assert_eq!(folded(b"Hello WORLD"), b"hello world");
        assert_eq!(folded("\u{212A}elvin \u{17F}".as_bytes()), b"kelvin s");
        // Other characters are left alone.
        assert_eq!(folded("É".as_bytes()), "É".as_bytes());
    }

    #[test]
    fn distinct_trigrams_are_found_once() {
        let found = text(Extractor::new().extract(b"abab"));
        assert_eq!(found, [pack(b'a', b'b', b'a'), pack(b'b', b'a', b'b')]);
    }

    #[test]
    fn trigrams_do_not_cross_lines() {
        let found = text(Extractor::new().extract(b"ab\ncd"));
        assert_eq!(found, Vec::new());
    }

    #[test]
    fn the_scratch_table_is_clean_for_the_next_file() {
        let mut extractor = Extractor::new();
        let first = text(extractor.extract(b"abc"));
        let second = text(extractor.extract(b"abc"));
        assert_eq!(first, second);
        assert_eq!(first.len(), 1);
    }

    #[test]
    fn binary_and_utf16_files_are_told_apart() {
        let mut extractor = Extractor::new();
        assert!(matches!(
            extractor.extract(b"text\0text"),
            Extraction::Binary
        ));
        assert!(matches!(
            extractor.extract(&[0xFF, 0xFE, b'a', 0]),
            Extraction::Opaque
        ));
        assert!(matches!(
            extractor.extract(b"\xEF\xBB\xBFplain"),
            Extraction::Text(_)
        ));
    }

    #[test]
    fn postings_round_trip_through_their_gaps() {
        let ids = [0, 1, 2, 127, 128, 300, 16_384, 1_000_000, 4_000_000_000];
        let mut postings = Postings::default();
        for id in ids {
            postings.push(id);
        }
        assert_eq!(postings.iter().collect::<Vec<_>>(), ids);
        assert_eq!(postings.len(), ids.len());
    }
}
