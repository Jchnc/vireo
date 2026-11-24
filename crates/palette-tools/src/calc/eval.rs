//! Parsing and evaluating the calculator's tokens in one pass.
//!
//! From the loosest operator to the tightest: `|`, `xor`, `&`, `<<` `>>`,
//! `+` `-`, `*` `/` `mod` `of`, unary `-` `+` `~`, `^`, then `!` and `%`.
//! A target such as `in km` or `in hex` ends the expression.

use super::funcs::{self, constant};
use super::lex::{Base, Token};
use super::num::{Failure, Num, Radix};
use super::quantity::{self, Quantity};
use super::units::{self, Unit};

/// How deep parentheses and prefix operators may nest.
const MAX_DEPTH: usize = 48;

/// What the expression used, which decides how its result is shown.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Seen {
    /// A number written in hex, binary or octal.
    pub based: bool,
    /// A bitwise operator.
    pub bitwise: bool,
}

/// What an expression came to.
#[derive(Debug)]
pub(super) struct Outcome {
    pub value: Quantity,
    /// The base asked for with `in hex`, if any.
    pub radix: Option<Radix>,
    pub seen: Seen,
}

/// What follows `in`, `to` or `as`.
enum Target {
    Radix(Radix),
    Unit(&'static Unit),
}

/// Evaluates `tokens`.
pub(super) fn evaluate(tokens: &[Token]) -> Result<Outcome, Failure> {
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
        seen: Seen::default(),
    };
    let (value, target) = parser.conversion()?;
    if let Some(token) = parser.peek() {
        return Err(format!("Unexpected {}", describe(token)));
    }
    Ok(Outcome {
        value: value.resolved()?,
        radix: match target {
            Some(Target::Radix(radix)) => Some(radix),
            _ => None,
        },
        seen: parser.seen,
    })
}

fn describe(token: &Token) -> String {
    match token {
        Token::Number(..) => "number".to_owned(),
        Token::Word(word) => format!("'{word}'"),
        Token::Plus => "'+'".to_owned(),
        Token::Minus => "'-'".to_owned(),
        Token::Star => "'*'".to_owned(),
        Token::Slash => "'/'".to_owned(),
        Token::Percent => "'%'".to_owned(),
        Token::Caret => "'^'".to_owned(),
        Token::Bang => "'!'".to_owned(),
        Token::Amp => "'&'".to_owned(),
        Token::Pipe => "'|'".to_owned(),
        Token::Tilde => "'~'".to_owned(),
        Token::Shl => "'<<'".to_owned(),
        Token::Shr => "'>>'".to_owned(),
        Token::Open => "'('".to_owned(),
        Token::Close => "')'".to_owned(),
        Token::Comma => "','".to_owned(),
    }
}

/// The words of the grammar, which are no names.
fn is_keyword(word: &str) -> bool {
    ["in", "to", "as", "of", "mod", "xor"]
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
}

struct Parser<'a> {
    tokens: &'a [Token],
    at: usize,
    depth: usize,
    seen: Seen,
}

type Parsed = Result<Quantity, Failure>;

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn peek_at(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.at + ahead)
    }

    fn eat(&mut self, token: &Token) -> bool {
        let found = self.peek() == Some(token);
        self.at += usize::from(found);
        found
    }

    /// Whether the next token is the word `keyword`.
    fn at_word(&self, keyword: &str) -> bool {
        matches!(self.peek(), Some(Token::Word(word)) if word.eq_ignore_ascii_case(keyword))
    }

    fn enter(&mut self) -> Result<(), Failure> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("The expression is nested too deeply".to_owned());
        }
        Ok(())
    }

    /// An expression and the `in …` that may end it.
    fn conversion(&mut self) -> Result<(Quantity, Option<Target>), Failure> {
        let value = self.or()?;
        if !(self.at_word("in") || self.at_word("to") || self.at_word("as")) {
            return Ok((value, None));
        }
        self.at += 1;
        let target = self.target()?;
        match target {
            Target::Unit(unit) => Ok((value.to_unit(unit)?, Some(Target::Unit(unit)))),
            Target::Radix(radix) => Ok((value, Some(Target::Radix(radix)))),
        }
    }

    fn target(&mut self) -> Result<Target, Failure> {
        let Some(Token::Word(word)) = self.peek().cloned() else {
            return Err("Name what to convert to".to_owned());
        };
        self.at += 1;
        if let Some(radix) = Radix::named(&word) {
            return Ok(Target::Radix(radix));
        }
        let unit = self.compound_unit(&word).or_else(|| units::find(&word));
        unit.map(Target::Unit)
            .ok_or_else(|| format!("Unknown unit '{word}'"))
    }

    /// A unit written with a slash, such as `km/h`, whose first word is
    /// `first` and was just read.
    fn compound_unit(&mut self, first: &str) -> Option<&'static Unit> {
        let (Some(Token::Slash), Some(Token::Word(second))) = (self.peek(), self.peek_at(1)) else {
            return None;
        };
        let unit = units::find(&format!("{first}/{second}"))?;
        self.at += 2;
        Some(unit)
    }

    fn or(&mut self) -> Parsed {
        let mut left = self.xor()?;
        while self.eat(&Token::Pipe) {
            let right = self.xor()?;
            left = self.bitwise(left, right, |a, b| Some(a | b))?;
        }
        Ok(left)
    }

    fn xor(&mut self) -> Parsed {
        let mut left = self.and()?;
        while self.at_word("xor") {
            self.at += 1;
            let right = self.and()?;
            left = self.bitwise(left, right, |a, b| Some(a ^ b))?;
        }
        Ok(left)
    }

    fn and(&mut self) -> Parsed {
        let mut left = self.shift()?;
        while self.eat(&Token::Amp) {
            let right = self.shift()?;
            left = self.bitwise(left, right, |a, b| Some(a & b))?;
        }
        Ok(left)
    }

    fn shift(&mut self) -> Parsed {
        let mut left = self.sum()?;
        loop {
            let left_shift = if self.eat(&Token::Shl) {
                true
            } else if self.eat(&Token::Shr) {
                false
            } else {
                return Ok(left);
            };
            let right = self.sum()?;
            left = self.bitwise(left, right, move |a, b| {
                let count = u32::try_from(b).ok().filter(|count| *count < 127)?;
                if left_shift {
                    a.checked_mul(1i128 << count)
                } else {
                    Some(a >> count)
                }
            })?;
        }
    }

    /// `f` of two whole numbers, which `None` says does not fit.
    fn bitwise(
        &mut self,
        a: Quantity,
        b: Quantity,
        f: impl Fn(i128, i128) -> Option<i128>,
    ) -> Parsed {
        self.seen.bitwise = true;
        let whole = |q: Quantity| {
            q.unitless()?
                .whole()
                .ok_or_else(|| "Bitwise operators take whole numbers".to_owned())
        };
        let result = f(whole(a)?, whole(b)?).ok_or_else(|| "The result does not fit".to_owned())?;
        Ok(Quantity::plain(Num::Int(result)))
    }

    fn sum(&mut self) -> Parsed {
        let mut left = self.product()?;
        loop {
            let subtract = if self.eat(&Token::Plus) {
                false
            } else if self.eat(&Token::Minus) {
                true
            } else {
                return Ok(left);
            };
            let right = self.product()?;
            left = quantity::add(left, right, subtract)?;
        }
    }

    fn product(&mut self) -> Parsed {
        let mut left = self.unary()?;
        loop {
            if self.at_word("of") && left.percent {
                self.at += 1;
                let right = self.unary()?;
                left = quantity::percent_of(left, right)?;
            } else if self.eat(&Token::Star) {
                left = quantity::mul(left, self.unary()?)?;
            } else if self.eat(&Token::Slash) {
                left = quantity::div(left, self.unary()?)?;
            } else if self.at_modulo() {
                self.at += 1;
                let right = self.unary()?;
                left = Quantity::plain(left.unitless()?.rem(right.unitless()?)?);
            } else if self.at_implicit_factor() {
                left = quantity::mul(left, self.unary()?)?;
            } else {
                return Ok(left);
            }
        }
    }

    /// Whether the next token is the modulo operator: `mod`, or a `%` that is
    /// followed by something to divide by rather than the end of a sum.
    fn at_modulo(&self) -> bool {
        self.at_word("mod") || (self.peek() == Some(&Token::Percent) && self.percent_is_modulo())
    }

    /// A `%` is a modulo when an operand follows it, and a percentage when
    /// an operator, `of` or the end does.
    fn percent_is_modulo(&self) -> bool {
        match self.peek_at(1) {
            Some(Token::Number(..) | Token::Open) => true,
            Some(Token::Word(word)) => !is_keyword(word) || word.eq_ignore_ascii_case("mod"),
            _ => false,
        }
    }

    /// A factor written next to another, as `2pi` or `2(3 + 4)`.
    fn at_implicit_factor(&self) -> bool {
        match self.peek() {
            Some(Token::Open) => true,
            Some(Token::Word(word)) => {
                !is_keyword(word) && (constant(word).is_some() || funcs::is_function(word))
            }
            _ => false,
        }
    }

    fn unary(&mut self) -> Parsed {
        self.enter()?;
        let result = if self.eat(&Token::Minus) {
            self.unary().and_then(Quantity::negated)
        } else if self.eat(&Token::Plus) {
            self.unary()
        } else if self.eat(&Token::Tilde) {
            self.unary()
                .and_then(|operand| self.bitwise(operand, operand, |a, _| Some(!a)))
        } else {
            self.power()
        };
        self.depth -= 1;
        result
    }

    fn power(&mut self) -> Parsed {
        let base = self.postfix()?;
        if !self.eat(&Token::Caret) {
            return Ok(base);
        }
        let exponent = self.unary()?;
        Ok(Quantity::plain(base.unitless()?.pow(exponent.unitless()?)?))
    }

    /// An atom with the `!` and `%` after it.
    fn postfix(&mut self) -> Parsed {
        let mut value = self.atom()?;
        loop {
            if self.eat(&Token::Bang) {
                value = Quantity::plain(funcs::factorial(value.unitless()?)?);
            } else if self.peek() == Some(&Token::Percent) && !self.percent_is_modulo() {
                self.at += 1;
                value = Quantity {
                    percent: true,
                    ..value.resolved()?
                };
            } else {
                return Ok(value);
            }
        }
    }

    fn atom(&mut self) -> Parsed {
        match self.peek().cloned() {
            Some(Token::Number(num, base)) => {
                self.at += 1;
                self.seen.based |= base == Base::Prefixed;
                Ok(self.with_unit(num))
            }
            Some(Token::Open) => {
                self.at += 1;
                self.enter()?;
                let (value, target) = self.conversion()?;
                if matches!(target, Some(Target::Radix(_))) {
                    return Err("A base goes at the end of the expression".to_owned());
                }
                self.depth -= 1;
                if self.eat(&Token::Close) {
                    Ok(value)
                } else {
                    Err("Missing ')'".to_owned())
                }
            }
            Some(Token::Word(word)) => {
                self.at += 1;
                self.word(&word)
            }
            Some(token) => Err(format!("Unexpected {}", describe(&token))),
            None => Err("The expression ends too soon".to_owned()),
        }
    }

    /// `num` with the unit written after it, if there is one.
    fn with_unit(&mut self, num: Num) -> Quantity {
        let Some(Token::Word(word)) = self.peek().cloned() else {
            return Quantity::plain(num);
        };
        if is_keyword(&word) || self.peek_at(1) == Some(&Token::Open) {
            return Quantity::plain(num);
        }
        self.at += 1;
        if let Some(unit) = self.compound_unit(&word).or_else(|| units::find(&word)) {
            Quantity::with_unit(num, unit)
        } else {
            // A constant or function after a number is a factor.
            self.at -= 1;
            Quantity::plain(num)
        }
    }

    /// A constant, a function with its arguments, or a unit by itself.
    fn word(&mut self, word: &str) -> Parsed {
        if self.peek() == Some(&Token::Open) && funcs::is_function(word) {
            self.at += 1;
            let args = self.arguments()?;
            return funcs::call(word, &args)?.ok_or_else(|| format!("Unknown function '{word}'"));
        }
        if let Some(value) = constant(word) {
            return Ok(Quantity::plain(Num::Float(value)));
        }
        match self.compound_unit(word).or_else(|| units::find(word)) {
            Some(unit) => Ok(Quantity::with_unit(Num::Int(1), unit)),
            None => Err(format!("Unknown name '{word}'")),
        }
    }

    /// The arguments of a call, after its `(`.
    fn arguments(&mut self) -> Result<Vec<Quantity>, Failure> {
        let mut args = Vec::new();
        if self.eat(&Token::Close) {
            return Ok(args);
        }
        self.enter()?;
        loop {
            args.push(self.or()?);
            if self.eat(&Token::Comma) {
                continue;
            }
            if self.eat(&Token::Close) {
                self.depth -= 1;
                return Ok(args);
            }
            return Err("Missing ')'".to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calc::lex::lex;
    use crate::calc::num::text;

    fn eval(input: &str) -> Result<Outcome, Failure> {
        evaluate(&lex(input)?)
    }

    /// The result as it is written, with its unit.
    fn show(input: &str) -> String {
        match eval(input) {
            Ok(outcome) => {
                let number = text(outcome.value.num, false);
                match outcome.value.unit {
                    Some(unit) => format!("{number} {}", unit.symbol),
                    None => number,
                }
            }
            Err(failure) => format!("error: {failure}"),
        }
    }

    #[test]
    fn operators_have_their_usual_precedence() {
        for (input, result) in [
            ("2 + 3 * 4", "14"),
            ("(2 + 3) * 4", "20"),
            ("10 - 4 - 3", "3"),
            ("100 / 10 / 5", "2"),
            ("2 ^ 3 ^ 2", "512"),
            ("-2 ^ 2", "-4"),
            ("2 ^ -1", "0.5"),
            ("2 * -3", "-6"),
            ("7 / 2", "3.5"),
            ("1 + 2 * 3 - 4 / 2", "5"),
            ("10 mod 3", "1"),
            ("10 % 3", "1"),
            ("2 ** 10", "1024"),
            ("2 × 3 ÷ 4", "1.5"),
        ] {
            assert_eq!(show(input), result, "{input}");
        }
    }

    #[test]
    fn the_float_noise_of_sums_is_rounded_away() {
        assert_eq!(show("0.1 + 0.2"), "0.3");
        assert_eq!(show("1 / 3"), "0.333333333333");
        assert_eq!(show("1.1 * 1.1"), "1.21");
    }

    #[test]
    fn percentages_are_of_what_they_are_added_to() {
        for (input, result) in [
            ("200 + 10%", "220"),
            ("200 - 10%", "180"),
            ("15% of 80", "12"),
            ("50% of 3 km", "1.5 km"),
            ("10% * 50", "5"),
            ("200 * 10%", "20"),
            ("100 + 20% + 10%", "132"),
            ("5 % 3", "2"),
            ("5 %(3)", "2"),
        ] {
            assert_eq!(show(input), result, "{input}");
        }
    }

    #[test]
    fn functions_and_constants_work_together() {
        for (input, result) in [
            ("sqrt(16) + 1", "5"),
            ("sqrt(2)", "1.41421356237"),
            ("pi", "3.14159265359"),
            ("2pi", "6.28318530718"),
            ("2 * pi * 3", "18.8495559215"),
            ("e ^ 2", "7.38905609893"),
            ("abs(-4.5)", "4.5"),
            ("round(3.14159, 2)", "3.14"),
            ("min(3, 1, 2) + max(1, 9)", "10"),
            ("log(1000)", "3"),
            ("ln(e)", "1"),
            ("cos(0)", "1"),
            ("sin(90 deg)", "1"),
            ("2(3 + 4)", "14"),
            ("(1 + 1)(2 + 2)", "8"),
            ("5!", "120"),
            ("3! + 4", "10"),
        ] {
            assert_eq!(show(input), result, "{input}");
        }
    }

    #[test]
    fn whole_numbers_are_exact_far_past_a_float() {
        assert_eq!(show("2 ^ 100"), "1267650600228229401496703205376");
        assert_eq!(show("9007199254740993 + 2"), "9007199254740995");
        assert_eq!(show("2 ^ 200"), "1.60693804426e60");
        assert_eq!(show("20!"), "2432902008176640000");
    }

    #[test]
    fn numbers_in_other_bases_and_bitwise_operators() {
        for (input, result) in [
            ("0xff + 1", "256"),
            ("0b1010 | 0b0101", "15"),
            ("0xff & 0x0f", "15"),
            ("0xf0 xor 0xff", "15"),
            ("1 << 10", "1024"),
            ("1024 >> 3", "128"),
            ("~0", "-1"),
            ("0o17", "15"),
            ("6 & 3 | 8", "10"),
            ("1 + 2 << 3", "24"),
        ] {
            assert_eq!(show(input), result, "{input}");
        }
        let outcome = eval("0xff + 1").expect("eval");
        assert!(outcome.seen.based && !outcome.seen.bitwise);
        assert!(eval("6 & 3").expect("eval").seen.bitwise);
    }

    #[test]
    fn units_convert_and_combine() {
        for (input, result) in [
            ("5 GiB in MB", "5368.70912 MB"),
            ("1 km to m", "1000 m"),
            ("100 km in mi", "62.1371192237 mi"),
            ("72 f in c", "22.2222222222 °C"),
            ("0 c to f", "32 °F"),
            ("90 min in h", "1.5 h"),
            ("2 h + 30 min", "2.5 h"),
            ("5 ft + 3 inch", "5.25 ft"),
            ("1 km + 500 m in m", "1500 m"),
            ("3 * 2 kg", "6 kg"),
            ("10 km / 2", "5 km"),
            ("10 km / 5 km", "2"),
            ("24 px in rem", "1.5 rem"),
            ("60 mph in km/h", "96.56064 km/h"),
            ("180 deg in rad", "3.14159265359 rad"),
            ("pi in deg", "180 °"),
            ("km in m", "1000 m"),
            ("1 gal in l", "3.785411784 l"),
        ] {
            assert_eq!(show(input), result, "{input}");
        }
    }

    #[test]
    fn a_base_ends_the_expression_and_is_kept_apart() {
        let outcome = eval("255 in hex").expect("eval");
        assert_eq!(outcome.radix, Some(Radix::Hex));
        assert_eq!(outcome.value.num, Num::Int(255));
        assert_eq!(
            eval("10 as binary").expect("eval").radix,
            Some(Radix::Binary)
        );
        assert!(eval("(255 in hex) + 1").is_err());
    }

    #[test]
    fn mistakes_are_named() {
        for (input, why) in [
            ("1 / 0", "Division by zero"),
            ("2 +", "The expression ends too soon"),
            ("(1 + 2", "Missing ')'"),
            ("1 2", "Unexpected number"),
            ("foo + 1", "Unknown name 'foo'"),
            ("5 km + 3", "Add numbers of the same unit"),
            ("5 km + 3 kg", "Cannot convert mass to length"),
            ("5 km * 2 km", "Units cannot be multiplied"),
            ("5 km in banana", "Unknown unit 'banana'"),
            ("5 in", "Name what to convert to"),
            ("sqrt(-1)", "The square root of a negative number"),
            ("1.5 & 1", "Bitwise operators take whole numbers"),
            ("1 << 200", "The result does not fit"),
            ("2 ^ 5000", "The result is too large"),
            (")", "Unexpected ')'"),
            ("5 kg in km", "Cannot convert mass to length"),
        ] {
            assert_eq!(show(input), format!("error: {why}"), "{input}");
        }
    }

    #[test]
    fn deep_nesting_is_refused_rather_than_overflowing_the_stack() {
        let deep = format!("{}1{}", "(".repeat(100), ")".repeat(100));
        assert!(eval(&deep).is_err());
        assert!(eval(&"-".repeat(150)).is_err());
        assert!(eval(&format!("{}1", "~".repeat(100))).is_err());
    }
}
