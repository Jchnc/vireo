//! Reading the calculator's text into tokens.

use super::num::{Failure, Num};

/// The longest expression read.
pub(super) const LONGEST: usize = 200;

/// How a number was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Base {
    Decimal,
    /// `0x`, `0b` or `0o`.
    Prefixed,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    Number(Num, Base),
    Word(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Bang,
    Amp,
    Pipe,
    Tilde,
    Shl,
    Shr,
    Open,
    Close,
    Comma,
}

/// Reads `text` into tokens.
pub(super) fn lex(text: &str) -> Result<Vec<Token>, Failure> {
    if text.chars().count() > LONGEST {
        return Err("The expression is too long".to_owned());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        at += 1;
        let token = match c {
            c if c.is_whitespace() => continue,
            '+' => Token::Plus,
            '-' | '−' => Token::Minus,
            '*' if next == Some('*') => {
                at += 1;
                Token::Caret
            }
            '*' | '×' | '·' => Token::Star,
            '/' | '÷' => Token::Slash,
            '%' => Token::Percent,
            '^' => Token::Caret,
            '!' => Token::Bang,
            '&' => Token::Amp,
            '|' => Token::Pipe,
            '~' => Token::Tilde,
            '<' if next == Some('<') => {
                at += 1;
                Token::Shl
            }
            '>' if next == Some('>') => {
                at += 1;
                Token::Shr
            }
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            c if c.is_ascii_digit() || (c == '.' && next.is_some_and(|n| n.is_ascii_digit())) => {
                let (token, used) = number(&chars[at - 1..])?;
                at += used - 1;
                token
            }
            c if c.is_alphabetic() || c == '_' || c == '°' => {
                let start = at - 1;
                while chars
                    .get(at)
                    .is_some_and(|c| c.is_alphanumeric() || *c == '_' || *c == '°')
                {
                    at += 1;
                }
                Token::Word(chars[start..at].iter().collect())
            }
            other => return Err(format!("Unexpected '{other}'")),
        };
        tokens.push(token);
    }
    Ok(tokens)
}

/// The number at the start of `chars`, and how many characters it takes.
fn number(chars: &[char]) -> Result<(Token, usize), Failure> {
    let radix = match (chars.first(), chars.get(1).map(char::to_ascii_lowercase)) {
        (Some('0'), Some('x')) => Some(16),
        (Some('0'), Some('b')) => Some(2),
        (Some('0'), Some('o')) => Some(8),
        _ => None,
    };
    if let Some(radix) = radix {
        let digits: String = chars[2..]
            .iter()
            .take_while(|c| c.is_digit(radix) || **c == '_')
            .filter(|c| **c != '_')
            .collect();
        let used = 2 + chars[2..]
            .iter()
            .take_while(|c| c.is_digit(radix) || **c == '_')
            .count();
        let value = i128::from_str_radix(&digits, radix)
            .map_err(|_| "A number written like that has no digits, or is too large".to_owned())?;
        return Ok((Token::Number(Num::Int(value), Base::Prefixed), used));
    }
    let mut used = 0;
    let mut text = String::new();
    let mut float = false;
    while let Some(&c) = chars.get(used) {
        match c {
            '0'..='9' => text.push(c),
            '_' => {}
            '.' if !float => {
                float = true;
                text.push(c);
            }
            'e' | 'E'
                if chars.get(used + 1).is_some_and(char::is_ascii_digit)
                    || (matches!(chars.get(used + 1), Some('+' | '-'))
                        && chars.get(used + 2).is_some_and(char::is_ascii_digit)) =>
            {
                float = true;
                text.push('e');
                text.push(chars[used + 1]);
                used += 1;
            }
            _ => break,
        }
        used += 1;
    }
    let number = if float {
        text.parse::<f64>().map(Num::Float).ok()
    } else {
        text.parse::<i128>()
            .map(Num::Int)
            .ok()
            .or_else(|| text.parse::<f64>().map(Num::Float).ok())
    };
    number
        .map(|number| (Token::Number(number, Base::Decimal), used))
        .ok_or_else(|| "Not a number".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn int(n: i128) -> Token {
        Token::Number(Num::Int(n), Base::Decimal)
    }

    #[test]
    fn numbers_and_operators_are_read() {
        assert_eq!(
            lex("2 + 3*4").expect("lex"),
            [int(2), Token::Plus, int(3), Token::Star, int(4)]
        );
        assert_eq!(lex("2**3").expect("lex")[1], Token::Caret);
        assert_eq!(lex("2×3÷4−1").expect("lex")[1], Token::Star);
        assert_eq!(lex("1 << 2 >> 1").expect("lex")[1], Token::Shl);
    }

    #[test]
    fn every_way_of_writing_a_number_is_read() {
        let number = |text: &str| match lex(text).expect("lex").as_slice() {
            [Token::Number(number, base)] => (*number, *base),
            other => panic!("{other:?}"),
        };
        assert_eq!(number("1_000"), (Num::Int(1000), Base::Decimal));
        assert_eq!(number("0xFF"), (Num::Int(255), Base::Prefixed));
        assert_eq!(number("0b1010"), (Num::Int(10), Base::Prefixed));
        assert_eq!(number("0o17"), (Num::Int(15), Base::Prefixed));
        assert_eq!(
            number("0xdead_beef"),
            (Num::Int(0xdead_beef), Base::Prefixed)
        );
        assert_eq!(number("1.5"), (Num::Float(1.5), Base::Decimal));
        assert_eq!(number(".5"), (Num::Float(0.5), Base::Decimal));
        assert_eq!(number("1e3"), (Num::Float(1000.0), Base::Decimal));
        assert_eq!(number("2.5E-2"), (Num::Float(0.025), Base::Decimal));
        // Too many digits for 128 bits are still a number.
        assert!(matches!(number("1".repeat(50).as_str()).0, Num::Float(_)));
    }

    #[test]
    fn a_number_followed_by_a_word_is_two_tokens() {
        assert_eq!(
            lex("5km").expect("lex"),
            [int(5), Token::Word("km".to_owned())]
        );
        // An `e` that starts no exponent is a word.
        assert_eq!(lex("2e").expect("lex")[1], Token::Word("e".to_owned()));
        assert_eq!(lex("90°").expect("lex")[1], Token::Word("°".to_owned()));
    }

    #[test]
    fn what_cannot_be_read_is_said() {
        assert_eq!(lex("2 $ 3"), Err("Unexpected '$'".to_owned()));
        assert!(lex("0x").is_err());
        assert!(lex("1.2.3").is_err() || lex("1.2.3").map(|t| t.len()) == Ok(2));
        assert!(lex(&"1+".repeat(150)).is_err());
    }
}
