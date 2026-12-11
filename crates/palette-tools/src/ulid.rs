//! ULIDs: 26 characters that sort by the time they were made.

use crate::args::{after_keyword, count};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

/// The most identifiers made at once.
const MOST: usize = 50;

/// Crockford's base32: no I, L, O or U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub(crate) struct Ulid;

/// A ULID: 48 bits of milliseconds since 1970, then 80 random ones, each
/// five bits a character.
fn make(rng: &mut dyn Rng, now_ms: i64) -> String {
    let mut random = [0u8; 10];
    rng.fill(&mut random);
    let random = random
        .iter()
        .fold(0u128, |all, byte| (all << 8) | u128::from(*byte));
    let millis = u128::from(u64::try_from(now_ms).unwrap_or(0)) & ((1 << 48) - 1);
    let value = (millis << 80) | random;
    (0..26)
        .map(|at| {
            let shift = 5 * (25 - at);
            char::from(ALPHABET[((value >> shift) & 31) as usize])
        })
        .collect()
}

impl PaletteTool for Ulid {
    fn name(&self) -> &'static str {
        "ULID"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Generate sortable ULIDs"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Fingerprint
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("ulid", "[count] [lower]", "ulid 5")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["ulid"]) else {
            return Vec::new();
        };
        let mut many = 1;
        let mut lower = false;
        for word in rest.split_whitespace() {
            if word.eq_ignore_ascii_case("lower") {
                lower = true;
            } else if let Some(number) = count(word, MOST) {
                many = number;
            } else {
                return Vec::new();
            }
        }
        let lines: Vec<String> = (0..many)
            .map(|_| {
                let ulid = make(rng, request.now_ms);
                if lower {
                    ulid.to_ascii_lowercase()
                } else {
                    ulid
                }
            })
            .collect();
        let detail = if many == 1 {
            "ULID".to_owned()
        } else {
            format!("{many} × ULID")
        };
        vec![Answer::new(Glyph::Fingerprint, detail, lines.join("\n")).fresh()]
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    #[test]
    fn a_ulid_is_26_characters_that_start_with_the_time() {
        let ulid = &ask("ulid")[0].text;
        assert_eq!(ulid.len(), 26);
        assert!(
            ulid.chars()
                .all(|c| "0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(c))
        );
        // The first ten characters hold the 48 bits of time.
        assert!(ulid.starts_with("01JDF12740"), "{ulid}");
    }

    #[test]
    fn options_set_the_count_and_the_case() {
        assert_eq!(ask("ulid 4")[0].text.lines().count(), 4);
        let lower = &ask("ulid lower")[0].text;
        assert_eq!(lower, &lower.to_ascii_lowercase());
        assert!(ask("ulid soon").is_empty());
    }
}
