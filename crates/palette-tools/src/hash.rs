//! Digests of text: MD5, SHA-1, SHA-256 and SHA-512.

use std::fmt::Write as _;

use sha1::{Digest as _, Sha1};
use sha2::{Sha256, Sha512};

use crate::args::{Input, after_keyword};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Hash;

/// A digest to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    const ALL: [Self; 4] = [Self::Md5, Self::Sha1, Self::Sha256, Self::Sha512];

    /// The algorithms offered for `hash`, which are the usual ones.
    const COMMON: [Self; 3] = [Self::Md5, Self::Sha1, Self::Sha256];

    fn keyword(self) -> &'static str {
        match self {
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
            Self::Sha512 => "sha512",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Md5 => "MD5",
            Self::Sha1 => "SHA-1",
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
        }
    }

    /// The digest of `bytes`, in lowercase hex.
    fn digest(self, bytes: &[u8]) -> String {
        match self {
            Self::Md5 => hex(&md5::compute(bytes).0),
            Self::Sha1 => hex(&Sha1::digest(bytes)),
            Self::Sha256 => hex(&Sha256::digest(bytes)),
            Self::Sha512 => hex(&Sha512::digest(bytes)),
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

impl PaletteTool for Hash {
    fn name(&self) -> &'static str {
        "Hash"
    }

    fn about(&self) -> &'static str {
        "MD5, SHA-1, SHA-256 and SHA-512 of text"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Hash
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[
            Usage::new("hash", "<text>", "hash hello"),
            Usage::new("sha256", "<text>", "sha256 hello"),
            Usage::new("md5", "<text>", "md5 hello"),
        ];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let (algorithms, rest) = match Algorithm::ALL.iter().find_map(|&algorithm| {
            after_keyword(request.text, &[algorithm.keyword()]).map(|rest| (algorithm, rest))
        }) {
            Some((algorithm, rest)) => (vec![algorithm], rest),
            None => match after_keyword(request.text, &["hash", "checksum", "digest"]) {
                Some(rest) => (Algorithm::COMMON.to_vec(), rest),
                None => return Vec::new(),
            },
        };
        let Some(input) = Input::of(request, rest) else {
            return Vec::new();
        };
        algorithms
            .into_iter()
            .map(|algorithm| {
                Answer::new(
                    Glyph::Hash,
                    input.describe(algorithm.name()),
                    algorithm.digest(input.text().as_bytes()),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{ask, ask_with};

    #[test]
    fn the_known_digests_of_abc() {
        assert_eq!(ask("md5 abc")[0].text, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            ask("sha1 abc")[0].text,
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            ask("sha256 abc")[0].text,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            ask("SHA512 abc")[0].text,
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn hash_offers_the_usual_algorithms() {
        let answers = ask("hash hello");
        let names: Vec<_> = answers.iter().map(|a| a.detail.as_str()).collect();
        assert_eq!(names, ["MD5", "SHA-1", "SHA-256"]);
    }

    #[test]
    fn the_selection_is_hashed_when_nothing_is_typed() {
        let answers = ask_with("sha1", Some("abc"), false);
        assert_eq!(answers[0].detail, "SHA-1 · selection");
        assert!(ask("sha1").is_empty());
    }
}
