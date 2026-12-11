//! The dynamic values a request may ask for in `{{$name}}`: ids, random numbers and times.
//!
//! They are a function of the moment and of a source of random numbers, both held by
//! [`Dynamic`], so a test can fix them. One value of it serves a whole request, so two
//! `{{$timestamp}}` of one request agree.

use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

/// The moment and the randomness the dynamic values are made of.
#[derive(Debug, Clone)]
pub struct Dynamic {
    /// Milliseconds since the Unix epoch.
    now_ms: i64,
    state: u64,
    /// Whether `processEnv` and `dotenv` may read the environment of the program.
    environment: bool,
}

impl Default for Dynamic {
    fn default() -> Self {
        Self::new()
    }
}

impl Dynamic {
    /// The clock of the machine and random numbers from the system.
    pub fn new() -> Self {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        let mut seed = [0_u8; 8];
        if getrandom::fill(&mut seed).is_err() {
            seed = now_ms.to_le_bytes();
        }
        Self::at(now_ms, u64::from_le_bytes(seed))
    }

    /// A fixed moment, in milliseconds since the Unix epoch, and a fixed seed.
    pub fn at(now_ms: i64, seed: u64) -> Self {
        Self {
            now_ms,
            // Zero would keep the generator at zero.
            state: seed | 1,
            environment: true,
        }
    }

    /// The same, with no access to the environment of the program: `processEnv` and `dotenv` have
    /// no value, as for a name that is not known. It is for a request that comes from a folder
    /// that is not trusted, which could send what the environment holds, such as keys and
    /// tokens, to any address.
    #[must_use]
    pub fn without_environment(mut self) -> Self {
        self.environment = false;
        self
    }

    /// The next random number: xorshift64*, which is plenty for ids and test data.
    fn next(&mut self) -> u64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number from `low` to `high`, both included.
    fn between(&mut self, low: i64, high: i64) -> i64 {
        let (low, high) = if low <= high {
            (low, high)
        } else {
            (high, low)
        };
        let span = u64::try_from(i128::from(high) - i128::from(low) + 1).unwrap_or(u64::MAX);
        let offset = i128::from(self.next() % span);
        i64::try_from(i128::from(low) + offset).unwrap_or(low)
    }

    /// A random version 4 UUID.
    fn uuid(&mut self) -> String {
        let (high, low) = (self.next(), self.next());
        let mut bytes = [high.to_be_bytes(), low.to_be_bytes()].concat();
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex = bytes
            .iter()
            .fold(String::with_capacity(32), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    }

    /// `length` characters of `alphabet`.
    fn characters(&mut self, alphabet: &str, length: usize) -> String {
        let alphabet: Vec<char> = alphabet.chars().collect();
        (0..length)
            .map(|_| alphabet[usize::try_from(self.next() % alphabet.len() as u64).unwrap_or(0)])
            .collect()
    }

    /// The value of the dynamic variable written `expression` (without its `$`), or `None`
    /// when there is none of that name.
    pub fn evaluate(&mut self, expression: &str) -> Option<String> {
        let (name, arguments) = split_call(expression);
        match name {
            "uuid" | "guid" | "random.uuid" => Some(self.uuid()),
            "timestamp" => {
                let at = self.now_ms + offset_ms(&arguments)?;
                Some((at.div_euclid(1000)).to_string())
            }
            "randomInt" | "random.integer" => {
                let (low, high) = bounds(&arguments, 0, 1000)?;
                Some(self.between(low, high).to_string())
            }
            "datetime" => {
                let format = arguments.first().map_or("iso8601", String::as_str);
                let skip = usize::from(!arguments.is_empty() && !is_number(&arguments[0]));
                let at = self.now_ms + offset_ms(&arguments[skip.min(arguments.len())..])?;
                match format.trim_matches('"').trim_matches('\'') {
                    "rfc1123" => Some(rfc1123(at)),
                    _ => Some(iso8601(at)),
                }
            }
            "processEnv" | "dotenv" => {
                let key = arguments.first()?;
                self.environment
                    .then(|| std::env::var(key).unwrap_or_default())
            }
            "random.alphabetic" => Some(self.characters(LETTERS, length(&arguments))),
            "random.alphanumeric" => Some(self.characters(ALPHANUMERIC, length(&arguments))),
            "random.hexadecimal" => Some(self.characters("0123456789abcdef", length(&arguments))),
            "random.email" => {
                let user = self.characters(&LETTERS.to_lowercase(), 8);
                Some(format!("{user}@example.test"))
            }
            _ => None,
        }
    }
}

const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const ALPHANUMERIC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// The name and arguments of `randomInt 1 10` or `random.integer(1, 10)`.
fn split_call(expression: &str) -> (&str, Vec<String>) {
    let expression = expression.trim();
    if let Some((name, rest)) = expression.split_once('(') {
        let inner = rest.trim_end().trim_end_matches(')');
        let arguments = inner
            .split(',')
            .map(|argument| argument.trim().to_owned())
            .filter(|argument| !argument.is_empty())
            .collect();
        return (name.trim(), arguments);
    }
    let mut words = expression.split_whitespace();
    let name = words.next().unwrap_or_default();
    (name, words.map(str::to_owned).collect())
}

fn is_number(text: &str) -> bool {
    text.parse::<i64>().is_ok()
}

/// The two numbers of `min max`, or the defaults when there are none.
fn bounds(arguments: &[String], low: i64, high: i64) -> Option<(i64, i64)> {
    match arguments {
        [] => Some((low, high)),
        [first, second, ..] => Some((first.parse().ok()?, second.parse().ok()?)),
        [_] => None,
    }
}

fn length(arguments: &[String]) -> usize {
    arguments
        .first()
        .and_then(|text| text.parse().ok())
        .unwrap_or(8)
        .min(4096)
}

/// The milliseconds of `-1 d` or `+2 h`; none at all is nothing.
fn offset_ms(arguments: &[String]) -> Option<i64> {
    let [amount, unit] = arguments else {
        return if arguments.is_empty() { Some(0) } else { None };
    };
    let amount: i64 = amount.parse().ok()?;
    let unit: i64 = match unit.as_str() {
        "ms" => 1,
        "s" => 1000,
        "m" => 60 * 1000,
        "h" => 3600 * 1000,
        "d" => 86_400 * 1000,
        "w" => 7 * 86_400 * 1000,
        "M" => 30 * 86_400 * 1000,
        "y" => 365 * 86_400 * 1000,
        _ => return None,
    };
    amount.checked_mul(unit)
}

/// The year, month and day of `days` days after 1970-01-01.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn iso8601(ms: i64) -> String {
    let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (year, month, day) = civil(days);
    let (hour, minute, second, milli) = (
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000,
    );
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

fn rfc1123(ms: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (days, of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (year, month, day) = civil(days);
    let weekday = DAYS[usize::try_from(days.rem_euclid(7)).unwrap_or(0)];
    let month_name = MONTHS[usize::try_from(month - 1).unwrap_or(0)];
    format!(
        "{weekday}, {day:02} {month_name} {year:04} {:02}:{:02}:{:02} GMT",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-11-25T12:30:45.123Z, a Wednesday.
    const MOMENT: i64 = 1_795_609_845_123;

    fn fixed() -> Dynamic {
        Dynamic::at(MOMENT, 42)
    }

    #[test]
    fn the_clock_formats_in_both_styles() {
        assert_eq!(iso8601(MOMENT), "2026-11-25T12:30:45.123Z");
        assert_eq!(rfc1123(MOMENT), "Wed, 25 Nov 2026 12:30:45 GMT");
        assert_eq!(iso8601(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc1123(951_782_400_000), "Tue, 29 Feb 2000 00:00:00 GMT");
    }

    #[test]
    fn timestamps_take_offsets() {
        let mut dynamic = fixed();
        assert_eq!(dynamic.evaluate("timestamp").as_deref(), Some("1795609845"));
        assert_eq!(
            dynamic.evaluate("timestamp -1 d").as_deref(),
            Some("1795523445")
        );
        assert_eq!(
            dynamic.evaluate("timestamp +2 h").as_deref(),
            Some("1795617045")
        );
        assert_eq!(dynamic.evaluate("timestamp 1 parsec"), None);
        assert_eq!(
            dynamic.evaluate("datetime iso8601 -1 d").as_deref(),
            Some("2026-11-24T12:30:45.123Z")
        );
        assert_eq!(
            dynamic.evaluate("datetime rfc1123").as_deref(),
            Some("Wed, 25 Nov 2026 12:30:45 GMT")
        );
        assert_eq!(
            dynamic.evaluate("datetime").as_deref(),
            Some("2026-11-25T12:30:45.123Z")
        );
    }

    #[test]
    fn uuids_are_version_four_and_follow_the_seed() {
        let first = fixed().evaluate("uuid").unwrap();
        assert_eq!(
            first,
            fixed().evaluate("$uuid".trim_start_matches('$')).unwrap()
        );
        assert_eq!(first.len(), 36);
        assert_eq!(first.as_bytes()[14], b'4');
        assert!(matches!(first.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        let mut dynamic = fixed();
        assert_ne!(dynamic.evaluate("uuid"), dynamic.evaluate("guid"));
    }

    #[test]
    fn random_numbers_stay_in_their_bounds() {
        let mut dynamic = fixed();
        for _ in 0..200 {
            let value: i64 = dynamic.evaluate("randomInt 5 8").unwrap().parse().unwrap();
            assert!((5..=8).contains(&value));
            let value: i64 = dynamic
                .evaluate("random.integer(-3, 3)")
                .unwrap()
                .parse()
                .unwrap();
            assert!((-3..=3).contains(&value));
        }
        assert!(dynamic.evaluate("randomInt 5").is_none());
        let plain: i64 = dynamic.evaluate("randomInt").unwrap().parse().unwrap();
        assert!((0..=1000).contains(&plain));
    }

    #[test]
    fn random_text_has_its_length_and_alphabet() {
        let mut dynamic = fixed();
        let letters = dynamic.evaluate("random.alphabetic(12)").unwrap();
        assert_eq!(letters.len(), 12);
        assert!(letters.chars().all(|c| c.is_ascii_alphabetic()));
        let hex = dynamic.evaluate("random.hexadecimal(5)").unwrap();
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()) && hex.len() == 5);
        assert!(
            dynamic
                .evaluate("random.email")
                .unwrap()
                .ends_with("@example.test")
        );
    }

    #[test]
    fn unknown_names_are_not_values() {
        assert_eq!(fixed().evaluate("nothing"), None);
    }

    #[test]
    fn the_environment_of_the_process_is_readable() {
        let name = "PATH";
        assert_eq!(
            fixed().evaluate(&format!("processEnv {name}")),
            Some(std::env::var(name).unwrap_or_default())
        );
    }

    #[test]
    fn a_request_that_may_not_read_the_environment_gets_no_value() {
        let mut closed = fixed().without_environment();

        assert_eq!(closed.evaluate("processEnv PATH"), None);
        assert_eq!(closed.evaluate("dotenv(PATH)"), None);
        // The rest is as it was.
        assert_eq!(closed.evaluate("timestamp"), fixed().evaluate("timestamp"));
    }
}
