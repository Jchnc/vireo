//! Unix file permissions, in numbers and in letters.

use crate::args::after_keyword;
use crate::{Answer, Glyph, PaletteTool, Request, Rng, Usage};

pub(crate) struct Chmod;

/// Permissions: the three classes of three bits, and the special bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mode(u16);

impl Mode {
    /// `755` or `0755`, `4755`: octal digits, special bits first.
    fn from_octal(text: &str) -> Option<Self> {
        if !(3..=4).contains(&text.len()) || !text.bytes().all(|byte| (b'0'..=b'7').contains(&byte))
        {
            return None;
        }
        u16::from_str_radix(text, 8).ok().map(Self)
    }

    /// `rwxr-xr-x`, with `s`, `S`, `t` and `T` for the special bits and an
    /// optional leading file type such as `-` or `d`.
    fn from_symbolic(text: &str) -> Option<Self> {
        let text = match text.len() {
            10 => text.get(1..)?,
            _ => text,
        };
        let bytes = text.as_bytes();
        if bytes.len() != 9 {
            return None;
        }
        let mut bits = 0u16;
        for (at, &byte) in bytes.iter().enumerate() {
            let class = at / 3;
            let allowed: &[u8] = match (at % 3, class) {
                (0, _) => b"r-",
                (1, _) => b"w-",
                (_, 2) => b"xtT-",
                _ => b"xsS-",
            };
            if !allowed.contains(&byte) {
                return None;
            }
            if matches!(byte, b'r' | b'w' | b'x' | b's' | b't') {
                bits |= 0o400 >> at;
            }
            if matches!(byte, b's' | b'S' | b't' | b'T') {
                bits |= 0o4000 >> class;
            }
        }
        Some(Self(bits))
    }

    fn octal(self) -> String {
        if self.0 > 0o777 {
            format!("{:04o}", self.0)
        } else {
            format!("{:03o}", self.0)
        }
    }

    fn symbolic(self) -> String {
        let mut text = String::with_capacity(9);
        for class in 0..3 {
            let shift = 6 - 3 * class;
            let bits = (self.0 >> shift) & 7;
            let special = self.0 & (0o4000 >> class) != 0;
            text.push(if bits & 4 != 0 { 'r' } else { '-' });
            text.push(if bits & 2 != 0 { 'w' } else { '-' });
            text.push(match (bits & 1 != 0, special, class) {
                (true, true, 2) => 't',
                (false, true, 2) => 'T',
                (true, true, _) => 's',
                (false, true, _) => 'S',
                (true, false, _) => 'x',
                (false, false, _) => '-',
            });
        }
        text
    }

    /// What each class may do, in words.
    fn explain(self) -> String {
        let mut parts: Vec<String> = ["Owner", "Group", "Others"]
            .iter()
            .enumerate()
            .map(|(class, name)| {
                let bits = (self.0 >> (6 - 3 * class)) & 7;
                let can: Vec<&str> = [(4, "read"), (2, "write"), (1, "execute")]
                    .into_iter()
                    .filter(|&(bit, _)| bits & bit != 0)
                    .map(|(_, word)| word)
                    .collect();
                let can = if can.is_empty() {
                    "nothing".to_owned()
                } else {
                    can.join(", ")
                };
                format!("{name}: {can}")
            })
            .collect();
        for (bit, word) in [(0o4000, "setuid"), (0o2000, "setgid"), (0o1000, "sticky")] {
            if self.0 & bit != 0 {
                parts.push(word.to_owned());
            }
        }
        parts.join(" · ")
    }
}

impl PaletteTool for Chmod {
    fn name(&self) -> &'static str {
        "Permissions"
    }

    fn remembers_request(&self) -> bool {
        true
    }

    fn about(&self) -> &'static str {
        "Explain chmod modes, in numbers and letters"
    }

    fn glyph(&self) -> Glyph {
        Glyph::Lock
    }

    fn usage(&self) -> &'static [Usage] {
        const USAGE: &[Usage] = &[Usage::new("chmod", "<755 | rwxr-xr-x>", "chmod 755")];
        USAGE
    }

    fn answer(&self, request: &Request<'_>, _: &mut dyn Rng) -> Vec<Answer> {
        let Some(rest) = after_keyword(request.text, &["chmod", "perm", "permissions"]) else {
            return Vec::new();
        };
        let typed = rest.trim();
        let (mode, written_octal) = match Mode::from_octal(typed) {
            Some(mode) => (mode, true),
            None => match Mode::from_symbolic(typed) {
                Some(mode) => (mode, false),
                None => return Vec::new(),
            },
        };
        let mut answers = Vec::new();
        if written_octal {
            answers.push(Answer::new(Glyph::Lock, "Letters", mode.symbolic()));
        } else {
            answers.push(Answer::new(Glyph::Lock, "Number", mode.octal()));
        }
        answers.push(Answer::new(Glyph::Lock, "What it allows", mode.explain()));
        answers.push(Answer::new(
            Glyph::Lock,
            "Command",
            format!("chmod {} <file>", mode.octal()),
        ));
        answers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::ask;

    #[test]
    fn the_usual_modes_read_both_ways() {
        for (octal, letters) in [
            ("755", "rwxr-xr-x"),
            ("644", "rw-r--r--"),
            ("600", "rw-------"),
            ("777", "rwxrwxrwx"),
            ("000", "---------"),
            ("4755", "rwsr-xr-x"),
            ("2755", "rwxr-sr-x"),
            ("1777", "rwxrwxrwt"),
            ("4644", "rwSr--r--"),
            ("1776", "rwxrwxrwT"),
        ] {
            let mode = Mode::from_octal(octal).expect("octal");
            assert_eq!(mode.symbolic(), letters, "{octal}");
            assert_eq!(Mode::from_symbolic(letters), Some(mode), "{letters}");
        }
    }

    #[test]
    fn a_file_type_before_the_letters_is_ignored() {
        assert_eq!(Mode::from_symbolic("-rw-r--r--"), Mode::from_octal("644"));
        assert_eq!(Mode::from_symbolic("drwxr-xr-x"), Mode::from_octal("755"));
    }

    #[test]
    fn what_is_not_a_mode_is_not_read() {
        for text in [
            "",
            "75",
            "758",
            "77777",
            "rwxrwxrw",
            "rwxrwxrwz",
            "xwrxwrxwr",
            "banana",
        ] {
            assert_eq!(
                Mode::from_octal(text).or(Mode::from_symbolic(text)),
                None,
                "{text}"
            );
        }
    }

    #[test]
    fn a_mode_is_explained_for_each_class() {
        assert_eq!(
            Mode::from_octal("754").expect("octal").explain(),
            "Owner: read, write, execute · Group: read, execute · Others: read"
        );
        assert_eq!(
            Mode::from_octal("4700").expect("octal").explain(),
            "Owner: read, write, execute · Group: nothing · Others: nothing · setuid"
        );
    }

    #[test]
    fn the_answers_give_the_other_spelling_and_the_command() {
        let answers = ask("chmod 755");
        assert_eq!(answers[0].text, "rwxr-xr-x");
        assert_eq!(answers[2].text, "chmod 755 <file>");
        assert_eq!(ask("chmod rw-r--r--")[0].text, "644");
        assert_eq!(ask("chmod 0755")[0].text, "rwxr-xr-x");
        assert!(ask("chmod 999").is_empty());
        assert!(ask("755").is_empty());
    }
}
