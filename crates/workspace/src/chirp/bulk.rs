//! A table of names and values as text, one row to a line, for editing many rows at once or
//! pasting them from somewhere else: `Name: value` for headers and `name=value` for the rest.
//! A row that is turned off is a line that starts with `# `.

use vireo_chirp::draft::Pair;

/// What stands between a name and its value on a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Separator {
    /// `Name: value`, as headers are written.
    Colon,
    /// `name=value`, as a query is written.
    Equals,
}

impl Separator {
    fn character(self) -> char {
        match self {
            Self::Colon => ':',
            Self::Equals => '=',
        }
    }

    /// What is written between a name and its value.
    fn written(self) -> &'static str {
        match self {
            Self::Colon => ": ",
            Self::Equals => "=",
        }
    }
}

/// `pairs` as lines of text.
pub(crate) fn to_text(pairs: &[Pair], separator: Separator) -> String {
    pairs
        .iter()
        .map(|pair| {
            let off = if pair.enabled { "" } else { "# " };
            format!("{off}{}{}{}", pair.key, separator.written(), pair.value)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rows the lines of `text` make. Blank lines are left out, and a line without a separator
/// is a name with no value.
pub(crate) fn from_text(text: &str, separator: Separator) -> Vec<Pair> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let (enabled, line) = match line.strip_prefix('#') {
                Some(rest) => (false, rest.trim_start()),
                None => (true, line),
            };
            if line.is_empty() {
                return None;
            }
            let (key, value) = line
                .split_once(separator.character())
                .map_or((line, ""), |(key, value)| (key, value));
            Some(Pair {
                enabled,
                key: key.trim().to_owned(),
                value: value.trim().to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_become_lines_and_come_back() {
        let pairs = vec![
            Pair::new("Accept", "application/json"),
            Pair {
                enabled: false,
                key: "X-Debug".to_owned(),
                value: "1".to_owned(),
            },
            Pair::new("Range", "bytes=0-9"),
        ];
        let text = to_text(&pairs, Separator::Colon);
        assert_eq!(
            text,
            "Accept: application/json\n# X-Debug: 1\nRange: bytes=0-9"
        );
        assert_eq!(from_text(&text, Separator::Colon), pairs);
    }

    #[test]
    fn a_value_may_hold_the_separator() {
        let rows = from_text("url=http://a/?x=1&y=2", Separator::Equals);
        assert_eq!(rows, vec![Pair::new("url", "http://a/?x=1&y=2")]);
        let rows = from_text("Host: example.com:8080", Separator::Colon);
        assert_eq!(rows, vec![Pair::new("Host", "example.com:8080")]);
    }

    #[test]
    fn blank_lines_go_and_a_bare_word_is_a_name() {
        let rows = from_text("\n  \nflag\n#\n# off=1\n", Separator::Equals);
        assert_eq!(
            rows,
            vec![
                Pair::new("flag", ""),
                Pair {
                    enabled: false,
                    key: "off".to_owned(),
                    value: "1".to_owned()
                }
            ]
        );
    }
}
