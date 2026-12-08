//! SQL, formatted by `sqlformat`, which reads it as words and punctuation and writes the lines
//! and the indentation again. It is not allowed to change a word: what it gives back must have
//! the same characters as the text, apart from the white space and the case of the letters.

use sqlformat::{Dialect, FormatOptions, Indent, QueryParams};

use crate::{Error, Indent as IndentKind, Options};

/// How many columns a query that fits is kept on one line, at most.
const INLINE: usize = 50;

pub fn format(text: &str, options: &Options) -> Result<String, Error> {
    let indent = match options.indent {
        IndentKind::Tabs => Indent::Tabs,
        IndentKind::Spaces(count) => Indent::Spaces(count.clamp(1, 8)),
    };
    let formatting = FormatOptions {
        indent,
        uppercase: None,
        lines_between_queries: 2,
        max_inline_block: INLINE,
        dialect: Dialect::Generic,
        ..FormatOptions::default()
    };
    let formatted = sqlformat::format(text, &QueryParams::None, &formatting);
    let formatted = formatted.trim_end().to_owned() + "\n";
    if letters(text) != letters(&formatted) {
        return Err(Error::Unsafe("its words differ".to_owned()));
    }
    Ok(if text.trim().is_empty() {
        String::new()
    } else {
        formatted
    })
}

/// What formatting must not change: every character that is not white space, in lower case.
fn letters(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format_default(text: &str) -> Result<String, Error> {
        format(text, &Options::default())
    }

    #[test]
    fn a_query_gets_a_line_for_each_clause() {
        let formatted =
            format_default("select a, b from t where a = 1 and b = 2 order by a").expect("formats");
        assert!(formatted.starts_with("select\n"), "{formatted}");
        assert!(formatted.contains("\nfrom\n"), "{formatted}");
        assert!(formatted.contains("\nwhere\n"), "{formatted}");
        assert!(formatted.ends_with('\n') && !formatted.ends_with("\n\n"));
    }

    #[test]
    fn what_is_formatted_is_left_as_it_is() {
        let once = format_default("SELECT id, name FROM users WHERE id = 1;").expect("formats");
        assert_eq!(format_default(&once).as_deref(), Ok(once.as_str()));
    }

    #[test]
    fn words_comments_and_strings_stay() {
        let text = "-- who\nselect 'a  b', \"c d\" /* note */ from t;";
        let formatted = format_default(text).expect("formats");
        assert!(formatted.contains("-- who"), "{formatted}");
        assert!(formatted.contains("'a  b'"), "{formatted}");
        assert!(formatted.contains("\"c d\""), "{formatted}");
        assert!(formatted.contains("/* note */"), "{formatted}");
    }

    #[test]
    fn the_case_of_the_words_is_kept() {
        let formatted = format_default("Select Id From Users").expect("formats");
        assert!(formatted.contains("Select"), "{formatted}");
        assert!(formatted.contains("Users"), "{formatted}");
    }

    #[test]
    fn indentation_follows_the_options() {
        let text = "select a from t where a in (select b from u)";
        let spaces = format(
            text,
            &Options {
                indent: IndentKind::Spaces(4),
                ..Options::default()
            },
        )
        .expect("formats");
        let tabs = format(
            text,
            &Options {
                indent: IndentKind::Tabs,
                ..Options::default()
            },
        )
        .expect("formats");
        assert!(tabs.contains("\n\t"), "{tabs:?}");
        assert!(!tabs.contains("\n  "), "{tabs:?}");
        assert!(spaces.contains("\n  "), "{spaces:?}");
    }

    #[test]
    fn statements_are_kept_apart_by_a_blank_line() {
        let formatted = format_default("select 1; select 2;").expect("formats");
        assert!(formatted.contains(";\n\nselect"), "{formatted:?}");
    }

    #[test]
    fn nothing_stays_nothing() {
        assert_eq!(format_default("  \n").as_deref(), Ok(""));
    }
}
