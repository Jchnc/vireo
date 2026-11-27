//! A hint about how well a passphrase holds up, for the person choosing one to protect an
//! exported file.
//!
//! It is a rough estimate of the guesses an attacker would need, from the kinds of characters
//! used and how many of them are not repeats or runs, and it knows a few of the passphrases
//! everyone tries first. It is a hint: only a passphrase that is too short is refused.

/// The fewest characters a passphrase for an exported file may have.
pub const MIN_PASSPHRASE: usize = 8;

/// How well a passphrase holds up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    /// Shorter than [`MIN_PASSPHRASE`], or nothing yet.
    TooShort,
    /// Guessed in moments.
    Weak,
    /// Holds against casual guessing.
    Fair,
    /// Holds against a determined attacker.
    Good,
    /// Holds against one with great means.
    Strong,
}

impl Strength {
    /// A word for it, as shown beside the field.
    pub fn label(self) -> &'static str {
        match self {
            Self::TooShort => "Too short",
            Self::Weak => "Weak",
            Self::Fair => "Fair",
            Self::Good => "Good",
            Self::Strong => "Strong",
        }
    }

    /// How many of the four steps of a meter it fills.
    pub fn steps(self) -> usize {
        match self {
            Self::TooShort => 0,
            Self::Weak => 1,
            Self::Fair => 2,
            Self::Good => 3,
            Self::Strong => 4,
        }
    }

    /// Whether a file may be protected with it.
    pub fn is_allowed(self) -> bool {
        self != Self::TooShort
    }

    /// What can be said to improve a passphrase that is not strong.
    pub fn advice(self) -> Option<&'static str> {
        match self {
            Self::TooShort => Some("Use at least 8 characters."),
            Self::Weak => {
                Some("Several unrelated words make a long passphrase that is easy to remember.")
            }
            Self::Fair => Some("A longer passphrase is stronger than a stranger one."),
            Self::Good | Self::Strong => None,
        }
    }

    /// The strength of `passphrase`.
    pub fn of(passphrase: &str) -> Self {
        let length = passphrase.chars().count();
        if length < MIN_PASSPHRASE {
            return Self::TooShort;
        }
        if COMMON
            .iter()
            .any(|common| passphrase.eq_ignore_ascii_case(common))
        {
            return Self::Weak;
        }
        let bits = bits(passphrase);
        if bits < 36.0 {
            Self::Weak
        } else if bits < 56.0 {
            Self::Fair
        } else if bits < 80.0 {
            Self::Good
        } else {
            Self::Strong
        }
    }
}

/// Passphrases tried before any others.
const COMMON: [&str; 16] = [
    "password",
    "password1",
    "passw0rd",
    "12345678",
    "123456789",
    "1234567890",
    "qwertyuiop",
    "qwerty123",
    "iloveyou",
    "letmein123",
    "welcome123",
    "administrator",
    "abcdefgh",
    "abc12345",
    "vireo123",
    "changeme",
];

/// The estimated bits of guessing a passphrase takes.
fn bits(passphrase: &str) -> f64 {
    let (mut lower, mut upper, mut digit, mut symbol, mut other) =
        (false, false, false, false, false);
    for character in passphrase.chars() {
        match character {
            'a'..='z' => lower = true,
            'A'..='Z' => upper = true,
            '0'..='9' => digit = true,
            c if c.is_ascii() => symbol = true,
            _ => other = true,
        }
    }
    let pool: f64 = [
        (lower, 26.0),
        (upper, 26.0),
        (digit, 10.0),
        (symbol, 33.0),
        (other, 100.0),
    ]
    .into_iter()
    .filter(|(used, _)| *used)
    .map(|(_, size)| size)
    .sum();
    effective_length(passphrase) * pool.max(2.0).log2()
}

/// How many characters count: one that repeats the one before, or goes on from it by one
/// (`aaa`, `abc`, `123`), adds next to nothing, and a character seen before adds little.
fn effective_length(passphrase: &str) -> f64 {
    let mut seen = Vec::new();
    let mut previous: Option<char> = None;
    let mut length = 0.0;
    for character in passphrase.chars() {
        let step =
            previous.map(|before| i64::from(u32::from(character)) - i64::from(u32::from(before)));
        length += match step {
            Some(-1..=1) => 0.1,
            _ if seen.contains(&character) => 0.5,
            _ => 1.0,
        };
        if !seen.contains(&character) {
            seen.push(character);
        }
        previous = Some(character);
    }
    length
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_passphrase_is_refused_and_a_long_one_is_not() {
        assert_eq!(Strength::of(""), Strength::TooShort);
        assert_eq!(Strength::of("abc123"), Strength::TooShort);
        assert!(!Strength::of("seven77").is_allowed());
        assert!(Strength::of("eight888").is_allowed());
    }

    #[test]
    fn what_everyone_tries_first_is_weak_whatever_its_length() {
        for common in ["password", "Password", "12345678", "qwertyuiop", "Vireo123"] {
            assert_eq!(Strength::of(common), Strength::Weak, "{common}");
        }
    }

    #[test]
    fn runs_and_repeats_do_not_make_a_passphrase_strong() {
        assert_eq!(Strength::of("aaaaaaaaaaaaaaaa"), Strength::Weak);
        assert_eq!(Strength::of("abcdefghijklmnop"), Strength::Weak);
        assert_eq!(Strength::of("1234567890123456"), Strength::Weak);
    }

    #[test]
    fn length_and_variety_raise_it_step_by_step() {
        let ladder = [
            Strength::of("tortoise"),
            Strength::of("Tortoise7"),
            Strength::of("correct horse battery"),
            Strength::of("Correct-horse battery staple 41!"),
        ];
        assert!(
            ladder.windows(2).all(|pair| pair[0] <= pair[1]),
            "{ladder:?}"
        );
        assert_eq!(ladder[3], Strength::Strong);
        assert!(ladder[0] < ladder[3]);
    }

    #[test]
    fn the_meter_and_the_words_follow_the_strength() {
        assert_eq!(Strength::TooShort.steps(), 0);
        assert_eq!(Strength::Strong.steps(), 4);
        assert_eq!(Strength::Good.label(), "Good");
        assert!(Strength::Strong.advice().is_none());
        assert!(Strength::Weak.advice().is_some());
    }
}
