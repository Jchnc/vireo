//! Numbers of the calculator: exact whole numbers while they fit in 128
//! bits, floating point beyond, and how both are written.

/// What a calculation fails with, in words.
pub(super) type Failure = String;

/// A number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Num {
    Int(i128),
    Float(f64),
}

/// The largest float that is read back as a whole number.
const WHOLE_LIMIT: f64 = 1.7e38;

/// Whole floats below this are written with every digit: they are exact.
const EXACT_FLOAT: f64 = 9_007_199_254_740_992.0;

/// Floats are written with this many significant digits, which is what they
/// hold with the rounding of the last ones left out.
const SIGNIFICANT: usize = 12;

impl Num {
    pub(super) fn float(self) -> f64 {
        match self {
            Self::Int(n) => n as f64,
            Self::Float(x) => x,
        }
    }

    /// The number as a whole one, if it is.
    pub(super) fn whole(self) -> Option<i128> {
        match self {
            Self::Int(n) => Some(n),
            Self::Float(x) if x.fract() == 0.0 && x.abs() < WHOLE_LIMIT => Some(x as i128),
            Self::Float(_) => None,
        }
    }

    /// A float that is a valid answer: finite.
    pub(super) fn checked(x: f64) -> Result<Self, Failure> {
        if x.is_nan() {
            Err("Not a number".to_owned())
        } else if x.is_infinite() {
            Err("The result is too large".to_owned())
        } else {
            Ok(Self::Float(x))
        }
    }

    pub(super) fn neg(self) -> Result<Self, Failure> {
        match self {
            Self::Int(n) => Ok(n.checked_neg().map_or(Self::Float(-(n as f64)), Self::Int)),
            Self::Float(x) => Self::checked(-x),
        }
    }

    pub(super) fn add(self, other: Self) -> Result<Self, Failure> {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Ok(a
                .checked_add(b)
                .map_or(Self::Float(a as f64 + b as f64), Self::Int)),
            _ => Self::checked(self.float() + other.float()),
        }
    }

    pub(super) fn mul(self, other: Self) -> Result<Self, Failure> {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Ok(a
                .checked_mul(b)
                .map_or(Self::Float(a as f64 * b as f64), Self::Int)),
            _ => Self::checked(self.float() * other.float()),
        }
    }

    /// A quotient that stays whole when the division is exact.
    pub(super) fn div(self, other: Self) -> Result<Self, Failure> {
        if other.float() == 0.0 {
            return Err("Division by zero".to_owned());
        }
        match (self, other) {
            (Self::Int(a), Self::Int(b)) if a.checked_rem(b) == Some(0) => Ok(a
                .checked_div(b)
                .map_or(Self::Float(a as f64 / b as f64), Self::Int)),
            _ => Self::checked(self.float() / other.float()),
        }
    }

    pub(super) fn rem(self, other: Self) -> Result<Self, Failure> {
        if other.float() == 0.0 {
            return Err("Division by zero".to_owned());
        }
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Ok(Self::Int(a.checked_rem(b).unwrap_or(0))),
            _ => Self::checked(self.float() % other.float()),
        }
    }

    pub(super) fn pow(self, exponent: Self) -> Result<Self, Failure> {
        if let (Self::Int(base), Self::Int(power)) = (self, exponent)
            && let Ok(power) = u32::try_from(power)
            && let Some(exact) = base.checked_pow(power)
        {
            return Ok(Self::Int(exact));
        }
        Self::checked(self.float().powf(exponent.float()))
    }

    pub(super) fn is_negative(self) -> bool {
        self.float() < 0.0
    }
}

/// `digits` with a comma before every group of three, counting from the end.
fn group(digits: &str) -> String {
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// `number`, a float written plainly, with its whole part grouped.
fn grouped(number: &str) -> String {
    let (sign, number) = number
        .strip_prefix('-')
        .map_or(("", number), |rest| ("-", rest));
    match number.split_once('.') {
        Some((whole, fraction)) => format!("{sign}{}.{fraction}", group(whole)),
        None => format!("{sign}{}", group(number)),
    }
}

/// A float with 12 significant digits and no trailing zeros: positional
/// between 1e-7 and 1e15, scientific beyond.
fn float_text(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    if x.fract() == 0.0 && x.abs() < EXACT_FLOAT {
        return format!("{x:.0}");
    }
    let scientific = format!("{:.*e}", SIGNIFICANT - 1, x.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let sign = if x < 0.0 { "-" } else { "" };
    if !(-7..15).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        return format!("{sign}{first}{point}{rest}e{exponent}");
    }
    if exponent >= 0 {
        let whole_len = exponent as usize + 1;
        let padded = format!("{digits:0<whole_len$}");
        let (whole, fraction) = padded.split_at(whole_len);
        let point = if fraction.is_empty() { "" } else { "." };
        format!("{sign}{whole}{point}{fraction}")
    } else {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
        format!("{sign}0.{zeros}{digits}")
    }
}

/// The number as text, with its whole part grouped by thousands when
/// `grouping` is set.
pub(super) fn text(num: Num, grouping: bool) -> String {
    let plain = match num {
        Num::Int(n) => n.to_string(),
        Num::Float(x) => float_text(x),
    };
    // Scientific notation has no whole part to group.
    if grouping && !plain.contains('e') {
        grouped(&plain)
    } else {
        plain
    }
}

/// A base to write whole numbers in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Radix {
    Decimal,
    Hex,
    Binary,
    Octal,
}

impl Radix {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Decimal => "Decimal",
            Self::Hex => "Hexadecimal",
            Self::Binary => "Binary",
            Self::Octal => "Octal",
        }
    }

    /// The radix a word names: `hex`, `binary`, `oct`, `dec`.
    pub(super) fn named(word: &str) -> Option<Self> {
        match word.to_ascii_lowercase().as_str() {
            "hex" | "hexadecimal" => Some(Self::Hex),
            "bin" | "binary" => Some(Self::Binary),
            "oct" | "octal" => Some(Self::Octal),
            "dec" | "decimal" => Some(Self::Decimal),
            _ => None,
        }
    }

    /// `n` with the prefix of the base; binary and hexadecimal digits are
    /// in groups of four, divided by `_`, when `grouping` is set.
    pub(super) fn text(self, n: i128, grouping: bool) -> String {
        let magnitude = n.unsigned_abs();
        let sign = if n < 0 { "-" } else { "" };
        let (prefix, digits) = match self {
            Self::Decimal => ("", text(Num::Int(n.abs()), grouping)),
            Self::Hex => ("0x", format!("{magnitude:x}")),
            Self::Binary => ("0b", format!("{magnitude:b}")),
            Self::Octal => ("0o", format!("{magnitude:o}")),
        };
        let digits = if grouping && matches!(self, Self::Binary) {
            nibbles(&digits)
        } else {
            digits
        };
        format!("{sign}{prefix}{digits}")
    }
}

/// `digits` in groups of four from the end, divided by `_`.
fn nibbles(digits: &str) -> String {
    let mut text = String::with_capacity(digits.len() + digits.len() / 4);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(4) {
            text.push('_');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(x: f64) -> String {
        text(Num::Float(x), false)
    }

    #[test]
    fn floats_are_written_with_twelve_digits_and_no_noise() {
        assert_eq!(written(0.1 + 0.2), "0.3");
        assert_eq!(written(1.0 / 3.0), "0.333333333333");
        assert_eq!(written(2.0 / 3.0), "0.666666666667");
        assert_eq!(written(std::f64::consts::PI), "3.14159265359");
        assert_eq!(written(-2.5), "-2.5");
        assert_eq!(written(100.0), "100");
        assert_eq!(written(0.0), "0");
        assert_eq!(written(1234.5678), "1234.5678");
    }

    #[test]
    fn very_large_and_small_floats_use_scientific_notation() {
        assert_eq!(written(1e16), "1e16");
        assert_eq!(written(1.5e20), "1.5e20");
        assert_eq!(written(-1.2345e-9), "-1.2345e-9");
        assert_eq!(written(0.000_001_5), "0.0000015");
        assert_eq!(written(2f64.powi(200)), "1.60693804426e60");
    }

    #[test]
    fn whole_floats_below_the_limit_keep_every_digit() {
        assert_eq!(written(123_456_789_012_345.0), "123456789012345");
        assert_eq!(written(2f64.powi(52)), "4503599627370496");
    }

    #[test]
    fn the_whole_part_is_grouped_by_thousands() {
        assert_eq!(text(Num::Int(1_234_567), true), "1,234,567");
        assert_eq!(text(Num::Int(-1000), true), "-1,000");
        assert_eq!(text(Num::Int(999), true), "999");
        assert_eq!(text(Num::Float(1234.5678), true), "1,234.5678");
        assert_eq!(text(Num::Float(1.5e20), true), "1.5e20");
        assert_eq!(text(Num::Int(1_234_567), false), "1234567");
    }

    #[test]
    fn whole_numbers_stay_exact_until_they_overflow() {
        let big = Num::Int(2).pow(Num::Int(100)).expect("power");
        assert_eq!(big, Num::Int(1 << 100));
        assert_eq!(text(big, false), "1267650600228229401496703205376");
        let past = Num::Int(2).pow(Num::Int(200)).expect("power");
        assert!(matches!(past, Num::Float(_)));
        let max = Num::Int(i128::MAX);
        assert!(matches!(max.add(Num::Int(1)), Ok(Num::Float(_))));
        assert!(matches!(max.mul(Num::Int(2)), Ok(Num::Float(_))));
        assert!(matches!(Num::Int(i128::MIN).neg(), Ok(Num::Float(_))));
    }

    #[test]
    fn division_is_exact_when_it_can_be() {
        assert_eq!(Num::Int(6).div(Num::Int(3)), Ok(Num::Int(2)));
        assert_eq!(Num::Int(7).div(Num::Int(2)), Ok(Num::Float(3.5)));
        assert!(Num::Int(1).div(Num::Int(0)).is_err());
        assert!(Num::Float(1.0).div(Num::Float(0.0)).is_err());
        assert!(Num::Int(5).rem(Num::Int(0)).is_err());
        assert_eq!(Num::Int(7).rem(Num::Int(3)), Ok(Num::Int(1)));
        assert_eq!(Num::Int(-7).rem(Num::Int(3)), Ok(Num::Int(-1)));
        assert_eq!(Num::Float(7.5).rem(Num::Int(2)), Ok(Num::Float(1.5)));
    }

    #[test]
    fn powers_of_ints_with_negative_or_fractional_exponents_are_floats() {
        assert_eq!(Num::Int(2).pow(Num::Int(-1)), Ok(Num::Float(0.5)));
        assert_eq!(Num::Int(4).pow(Num::Float(0.5)), Ok(Num::Float(2.0)));
        assert!(Num::Int(-8).pow(Num::Float(0.5)).is_err());
        assert!(Num::Float(10.0).pow(Num::Int(400)).is_err());
    }

    #[test]
    fn floats_that_are_whole_are_whole_numbers() {
        assert_eq!(Num::Float(255.0).whole(), Some(255));
        assert_eq!(Num::Float(2.5).whole(), None);
        assert_eq!(Num::Float(1e300).whole(), None);
    }

    #[test]
    fn whole_numbers_are_written_in_every_base() {
        assert_eq!(Radix::Hex.text(255, true), "0xff");
        assert_eq!(Radix::Hex.text(-255, true), "-0xff");
        assert_eq!(Radix::Binary.text(255, true), "0b1111_1111");
        assert_eq!(Radix::Binary.text(255, false), "0b11111111");
        assert_eq!(Radix::Binary.text(5, true), "0b101");
        assert_eq!(Radix::Octal.text(8, true), "0o10");
        assert_eq!(Radix::Decimal.text(1_000, true), "1,000");
        assert_eq!(Radix::named("HEX"), Some(Radix::Hex));
        assert_eq!(Radix::named("sixteen"), None);
    }
}
