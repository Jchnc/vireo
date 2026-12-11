//! UUIDs: version 4, random, and version 7, ordered by the time they were
//! made.

use std::fmt::Write as _;

use crate::args::{after_keyword, count};
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

/// The most identifiers made at once.
const MOST: usize = 50;

pub(crate) struct Uuid;

/// Which UUIDs are asked for, and how they are written.
#[derive(Debug, Default, PartialEq, Eq)]
struct Options {
    versions: Vec<Version>,
    count: usize,
    upper: bool,
    compact: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Version {
    V4,
    V7,
    Nil,
}

impl Version {
    fn name(self) -> &'static str {
        match self {
            Self::V4 => "UUID v4",
            Self::V7 => "UUID v7",
            Self::Nil => "Nil UUID",
        }
    }
}

impl Options {
    /// Reads the words after the keyword; `None` when one is not an option.
    fn parse(rest: &str) -> Option<Self> {
        let mut options = Self {
            count: 1,
            ..Self::default()
        };
        for word in rest.split_whitespace() {
            match word.to_ascii_lowercase().as_str() {
                "v4" => options.versions.push(Version::V4),
                "v7" => options.versions.push(Version::V7),
                "nil" | "empty" => options.versions.push(Version::Nil),
                "upper" | "uppercase" => options.upper = true,
                "nodash" | "nodashes" | "compact" | "simple" => options.compact = true,
                number => options.count = count(number, MOST)?,
            }
        }
        if options.versions.is_empty() {
            // Both kinds to choose from, unless many are wanted.
            options.versions = if options.count == 1 {
                vec![Version::V4, Version::V7]
            } else {
                vec![Version::V4]
            };
        }
        Some(options)
    }
}

/// 16 bytes of a version 4 UUID: random but for the version and variant.
fn v4(rng: &mut dyn Rng) -> [u8; 16] {
    let mut bytes = [0; 16];
    rng.fill(&mut bytes);
    stamp(bytes, 4)
}

/// 16 bytes of a version 7 UUID: the milliseconds since 1970 in the first
/// 48 bits, then random ones.
fn v7(rng: &mut dyn Rng, now_ms: i64) -> [u8; 16] {
    let mut bytes = [0; 16];
    rng.fill(&mut bytes);
    let millis = u64::try_from(now_ms).unwrap_or(0).to_be_bytes();
    bytes[..6].copy_from_slice(&millis[2..]);
    stamp(bytes, 7)
}

/// Sets the version in the top bits of the 7th byte, and the variant of
/// RFC 9562 in the 9th.
fn stamp(mut bytes: [u8; 16], version: u8) -> [u8; 16] {
    bytes[6] = (bytes[6] & 0x0f) | (version << 4);
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes
}

fn write(bytes: [u8; 16], options: &Options) -> String {
    let mut text = String::with_capacity(36);
    for (at, byte) in bytes.iter().enumerate() {
        if !options.compact && matches!(at, 4 | 6 | 8 | 10) {
            text.push('-');
        }
        let _ = write!(text, "{byte:02x}");
    }
    if options.upper {
        text.make_ascii_uppercase();
    }
    text
}

impl PaletteTool for Uuid {
    fn name(&self) -> &'static str {
        "UUID"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Generate UUID v4 and v7"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Fingerprint
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new(
            "uuid",
            "[v4|v7] [count] [upper] [nodash]",
            "uuid v7",
        )];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, rng: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["uuid", "guid"]) else {
            return Vec::new();
        };
        let Some(options) = Options::parse(rest) else {
            return Vec::new();
        };
        options
            .versions
            .iter()
            .map(|&version| {
                let lines: Vec<String> = (0..options.count)
                    .map(|_| {
                        let bytes = match version {
                            Version::V4 => v4(rng),
                            Version::V7 => v7(rng, request.now_ms),
                            Version::Nil => [0; 16],
                        };
                        write(bytes, &options)
                    })
                    .collect();
                let detail = match options.count {
                    1 => version.name().to_owned(),
                    many => format!("{many} × {}", version.name()),
                };
                Answer::new(Glyph::Fingerprint, detail, lines.join("\n")).fresh()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::ask;

    #[test]
    fn a_bare_keyword_offers_both_versions() {
        let answers = ask("uuid");
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0].detail, "UUID v4");
        assert_eq!(answers[1].detail, "UUID v7");
        assert!(answers.iter().all(|answer| answer.fresh));
    }

    #[test]
    fn a_version_4_uuid_has_its_version_and_variant() {
        let uuid = &ask("uuid v4")[0].text;
        assert_eq!(uuid.len(), 36);
        let parts: Vec<_> = uuid.split('-').collect();
        assert_eq!(
            parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(parts[2].starts_with('4'));
        assert!(matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'));
    }

    #[test]
    fn a_version_7_uuid_starts_with_the_time() {
        let uuid = &ask("uuid v7")[0].text;
        // 1732450000000 ms is 0x0193_5e11_1c80.
        assert!(uuid.starts_with("01935e11-1c80-7"), "{uuid}");
    }

    #[test]
    fn many_uuids_are_one_answer_of_many_lines() {
        let answers = ask("uuid 5");
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].text.lines().count(), 5);
        assert_eq!(answers[0].detail, "5 × UUID v4");
        assert!(answers[0].title.ends_with('…'));
    }

    #[test]
    fn options_change_how_it_is_written() {
        let compact = &ask("guid v4 nodash upper")[0].text;
        assert_eq!(compact.len(), 32);
        assert_eq!(compact, &compact.to_ascii_uppercase());
        assert_eq!(
            ask("uuid nil")[0].text,
            "00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn other_words_and_counts_are_not_asked_for() {
        assert!(ask("uuid banana").is_empty());
        assert!(ask("uuid 0").is_empty());
        assert!(ask("uuid 99").is_empty());
        assert!(ask("uuids").is_empty());
    }
}
