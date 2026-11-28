//! Reading an expression's text into words.

/// A word of an expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    /// A name, or a keyword.
    Name(String),
    /// An `int` or a `long`.
    Int(i64, bool),
    /// A `double` or a `float`.
    Float(f64, bool),
    /// A `char`.
    Char(u16),
    /// A string.
    Str(String),
    /// An operator or a mark: `+`, `==`, `(`.
    Op(&'static str),
}

/// The operators, the longer ones first so that `>>>` is not read as `>` three times.
const OPERATORS: &[&str] = &[
    ">>>", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "->", "::", "+", "-", "*", "/", "%",
    "<", ">", "!", "~", "&", "|", "^", "?", ":", "(", ")", "[", "]", "{", "}", ",", ".", "=",
];

/// Reads the words of `text`.
pub fn lex(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        if ch.is_whitespace() {
            at += 1;
        } else if ch.is_ascii_digit()
            || (ch == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit))
        {
            let (token, next) = number(&chars, at)?;
            tokens.push(token);
            at = next;
        } else if ch.is_alphabetic() || ch == '_' || ch == '$' {
            let end = chars[at..]
                .iter()
                .position(|ch| !(ch.is_alphanumeric() || *ch == '_' || *ch == '$'))
                .map_or(chars.len(), |length| at + length);
            tokens.push(Token::Name(chars[at..end].iter().collect()));
            at = end;
        } else if ch == '"' || ch == '\'' {
            let (token, next) = quoted(&chars, at)?;
            tokens.push(token);
            at = next;
        } else {
            let rest: String = chars[at..chars.len().min(at + 3)].iter().collect();
            let Some(operator) = OPERATORS.iter().find(|op| rest.starts_with(**op)) else {
                return Err(format!("Unexpected \"{ch}\" in the expression."));
            };
            tokens.push(Token::Op(operator));
            at += operator.len();
        }
    }
    Ok(tokens)
}

fn number(chars: &[char], start: usize) -> Result<(Token, usize), String> {
    let mut at = start;
    let hex = chars[at] == '0' && matches!(chars.get(at + 1), Some('x' | 'X'));
    if hex {
        at += 2;
    }
    let mut digits = String::new();
    let mut fractional = false;
    while let Some(ch) = chars.get(at) {
        let exponent_sign =
            !hex && matches!(ch, '+' | '-') && matches!(digits.chars().last(), Some('e' | 'E'));
        match ch {
            '_' => {}
            '.' if !hex && !fractional && chars.get(at + 1).is_some_and(char::is_ascii_digit) => {
                fractional = true;
                digits.push('.');
            }
            'e' | 'E' if !hex => {
                fractional = true;
                digits.push('e');
            }
            ch if exponent_sign => digits.push(*ch),
            ch if ch.is_ascii_hexdigit() && (hex || ch.is_ascii_digit()) => digits.push(*ch),
            _ => break,
        }
        at += 1;
    }
    let suffix = chars.get(at).copied();
    let bad = || format!("\"{digits}\" is not a number.");
    let token = match suffix {
        Some('L' | 'l') => {
            at += 1;
            Token::Int(parse_int(&digits, hex).ok_or_else(bad)?, true)
        }
        Some('f' | 'F') if !hex => {
            at += 1;
            Token::Float(digits.parse().map_err(|_| bad())?, true)
        }
        Some('d' | 'D') if !hex => {
            at += 1;
            Token::Float(digits.parse().map_err(|_| bad())?, false)
        }
        _ if fractional => Token::Float(digits.parse().map_err(|_| bad())?, false),
        _ => Token::Int(parse_int(&digits, hex).ok_or_else(bad)?, false),
    };
    Ok((token, at))
}

fn parse_int(digits: &str, hex: bool) -> Option<i64> {
    if hex {
        u64::from_str_radix(digits, 16).ok().map(u64::cast_signed)
    } else {
        digits.parse().ok()
    }
}

fn quoted(chars: &[char], start: usize) -> Result<(Token, usize), String> {
    let quote = chars[start];
    let mut text = String::new();
    let mut at = start + 1;
    loop {
        let Some(ch) = chars.get(at).copied() else {
            return Err("The text is not closed.".to_owned());
        };
        at += 1;
        if ch == quote {
            break;
        }
        if ch != '\\' {
            text.push(ch);
            continue;
        }
        let escaped = chars.get(at).copied().ok_or("The text is not closed.")?;
        at += 1;
        text.push(match escaped {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            '0' => '\0',
            'u' => {
                let code: String = chars
                    .get(at..at + 4)
                    .ok_or("A \\u escape is short.")?
                    .iter()
                    .collect();
                at += 4;
                let unit = u32::from_str_radix(&code, 16).map_err(|_| "A \\u escape is wrong.")?;
                char::from_u32(unit).unwrap_or('\u{fffd}')
            }
            other => other,
        });
    }
    if quote == '"' {
        return Ok((Token::Str(text), at));
    }
    let mut units = text.encode_utf16();
    match (units.next(), units.next()) {
        (Some(unit), None) => Ok((Token::Char(unit), at)),
        _ => Err("A char is one character.".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_have_their_kinds() {
        assert_eq!(
            lex("1 2L 0x1F 1.5 2f 3d 1e3 1_000").expect("words"),
            [
                Token::Int(1, false),
                Token::Int(2, true),
                Token::Int(31, false),
                Token::Float(1.5, false),
                Token::Float(2.0, true),
                Token::Float(3.0, false),
                Token::Float(1000.0, false),
                Token::Int(1000, false),
            ]
        );
    }

    #[test]
    fn texts_and_chars_have_escapes() {
        assert_eq!(
            lex(r#""a\n\"b" 'x' 'A'"#).expect("words"),
            [
                Token::Str("a\n\"b".to_owned()),
                Token::Char(u16::from(b'x')),
                Token::Char(0x41),
            ]
        );
        assert!(lex("\"open").is_err());
        assert!(lex("'ab'").is_err());
    }

    #[test]
    fn the_longest_operator_wins() {
        assert_eq!(
            lex("a>>>b>=c").expect("words"),
            [
                Token::Name("a".to_owned()),
                Token::Op(">>>"),
                Token::Name("b".to_owned()),
                Token::Op(">="),
                Token::Name("c".to_owned()),
            ]
        );
        assert!(lex("a # b").is_err());
    }
}
