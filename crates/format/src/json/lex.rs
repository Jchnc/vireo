use crate::Error;

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `{` or `[`.
    Open,
    /// `}` or `]`.
    Close,
    /// `,`.
    Comma,
    /// `:`.
    Colon,
    /// A string, quotes included.
    Str,
    /// A number, `true`, `false` or `null`.
    Atom,
    /// `// …` up to the end of the line.
    LineComment,
    /// `/* … */`.
    BlockComment,
}

impl Kind {
    pub fn is_comment(self) -> bool {
        matches!(self, Self::LineComment | Self::BlockComment)
    }
}

/// A piece of the text.
#[derive(Debug, Clone, Copy)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// Line breaks between the token before and this one.
    pub newlines_before: usize,
}

/// Cuts `text` into tokens, checking strings and atoms.
pub fn lex(text: &str) -> Result<Vec<Token>, Error> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::with_capacity(text.len() / 6);
    let mut at = 0;
    let mut newlines = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let start = at;
        let kind = match byte {
            b'\n' => {
                newlines += 1;
                at += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' | 0x0c => {
                at += 1;
                continue;
            }
            // A byte order mark at the start is whitespace.
            0xEF if text[at..].starts_with('\u{feff}') => {
                at += 3;
                continue;
            }
            b'{' | b'[' => {
                at += 1;
                Kind::Open
            }
            b'}' | b']' => {
                at += 1;
                Kind::Close
            }
            b',' => {
                at += 1;
                Kind::Comma
            }
            b':' => {
                at += 1;
                Kind::Colon
            }
            b'"' => {
                at = string_end(text, at)?;
                Kind::Str
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                at = text[at..].find('\n').map_or(text.len(), |end| at + end);
                Kind::LineComment
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let Some(end) = text[at + 2..].find("*/") else {
                    return Err(Error::syntax_at(text, at, "this comment never ends"));
                };
                at += end + 4;
                Kind::BlockComment
            }
            _ => {
                while at < bytes.len() && !is_delimiter(bytes[at]) {
                    at += 1;
                }
                if !is_atom(&text[start..at]) {
                    let found = text[start..at].chars().next().unwrap_or(' ');
                    return Err(Error::syntax_at(
                        text,
                        start,
                        format!("unexpected `{found}`"),
                    ));
                }
                Kind::Atom
            }
        };
        tokens.push(Token {
            kind,
            start,
            end: at,
            newlines_before: newlines,
        });
        newlines = 0;
    }
    Ok(tokens)
}

fn is_delimiter(byte: u8) -> bool {
    matches!(
        byte,
        b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'[' | b']' | b',' | b':' | b'"' | b'/' | 0x0c
    )
}

/// The end of the string that starts at `start`.
fn string_end(text: &str, start: usize) -> Result<usize, Error> {
    let bytes = text.as_bytes();
    let mut at = start + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => return Ok(at + 1),
            b'\\' => {
                at += match bytes.get(at + 1) {
                    Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => 2,
                    Some(b'u')
                        if bytes
                            .get(at + 2..at + 6)
                            .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit)) =>
                    {
                        6
                    }
                    _ => return Err(Error::syntax_at(text, at, "this escape is not valid")),
                };
            }
            b'\n' => break,
            _ => at += 1,
        }
    }
    Err(Error::syntax_at(text, start, "this string never ends"))
}

/// Whether `word` is a number, `true`, `false` or `null`.
fn is_atom(word: &str) -> bool {
    if matches!(word, "true" | "false" | "null") {
        return true;
    }
    let digits = |rest: &str| -> Option<usize> {
        let count = rest.bytes().take_while(u8::is_ascii_digit).count();
        (count > 0).then_some(count)
    };
    let mut rest = word.strip_prefix('-').unwrap_or(word);
    match digits(rest) {
        Some(count) if count > 1 && rest.starts_with('0') => return false,
        Some(count) => rest = &rest[count..],
        None => return false,
    }
    if let Some(fraction) = rest.strip_prefix('.') {
        match digits(fraction) {
            Some(count) => rest = &fraction[count..],
            None => return false,
        }
    }
    if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        match digits(exponent) {
            Some(count) => rest = &exponent[count..],
            None => return false,
        }
    }
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_json_numbers() {
        for good in ["0", "-1", "12.5", "1e9", "-0.5E-3", "10", "true", "null"] {
            assert!(is_atom(good), "{good}");
        }
        for bad in [
            "01",
            "1.",
            ".5",
            "+1",
            "0x10",
            "NaN",
            "undefined",
            "-",
            "1e",
            "1_000",
        ] {
            assert!(!is_atom(bad), "{bad}");
        }
    }

    #[test]
    fn counts_the_line_breaks_before_tokens() {
        let tokens = lex("[1,\n\n2 /* a\nb */ ]").expect("lexes");
        let breaks: Vec<_> = tokens.iter().map(|token| token.newlines_before).collect();
        assert_eq!(breaks, [0, 0, 0, 2, 0, 0]);
    }

    #[test]
    fn reports_where_a_string_does_not_end() {
        let err = lex("{\n  \"a: 1\n}").expect_err("unterminated");
        assert_eq!(
            err.to_string(),
            "syntax error at line 2, column 3: this string never ends"
        );
    }
}
