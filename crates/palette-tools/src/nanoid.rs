//! Nano IDs: short, URL-safe random identifiers.

use crate::args::{after_keyword, count};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

/// The characters of a Nano ID: 64 of them, so that six random bits pick one
/// and no character is likelier than another.
const ALPHABET: &[u8; 64] = b"useandom-26T198340PX75pxJACKVERYMINDBUSHWOLF_GQZbfghjklqvwyzrict";

/// The length of the usual Nano ID, and the longest one made.
const DEFAULT: usize = 21;
const LONGEST: usize = 256;

pub(crate) struct Nanoid;

fn make(rng: &mut dyn Rng, length: usize) -> String {
    let mut bytes = vec![0u8; length];
    rng.fill(&mut bytes);
    bytes
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte & 63)]))
        .collect()
}

impl PaletteTool for Nanoid {
    fn name(&self) -> &'static str {
        "Nano ID"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Generate short URL-safe ids"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Fingerprint
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("nanoid", "[length]", "nanoid 12")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["nanoid", "nano"]) else {
            return Vec::new();
        };
        let length = if rest.is_empty() {
            DEFAULT
        } else if let Some(length) = count(rest, LONGEST) {
            length
        } else {
            return Vec::new();
        };
        vec![
            Answer::new(
                Glyph::Fingerprint,
                format!("Nano ID · {length} characters"),
                make(rng, length),
            )
            .fresh(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    #[test]
    fn an_id_has_the_usual_length_and_the_url_safe_characters() {
        let id = &ask("nanoid")[0].text;
        assert_eq!(id.len(), 21);
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        );
    }

    #[test]
    fn the_length_can_be_asked_for_within_limits() {
        assert_eq!(ask("nanoid 8")[0].text.len(), 8);
        assert_eq!(ask("nanoid 256")[0].text.len(), 256);
        assert!(ask("nanoid 0").is_empty());
        assert!(ask("nanoid 257").is_empty());
        assert!(ask("nanoid x").is_empty());
    }

    #[test]
    fn the_alphabet_has_no_repeated_character() {
        let mut sorted = super::ALPHABET.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), 64);
    }
}
