//! Reading what follows a tool's keyword.

use crate::Request;

/// The first word of `text`, and what follows it with the blanks between
/// cut off.
pub(crate) fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

/// What follows the first word of `text`, when that word is one of
/// `keywords`, in any case.
pub(crate) fn after_keyword<'a>(text: &'a str, keywords: &[&str]) -> Option<&'a str> {
    let (word, rest) = split_word(text);
    keywords
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
        .then_some(rest)
}

/// The text a tool works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input<'a> {
    /// What was typed after the keyword.
    Typed(&'a str),
    /// The selection of the editor, when nothing was typed.
    Selection(&'a str),
}

impl<'a> Input<'a> {
    /// What typed text there is, else the selection.
    pub(crate) fn of(request: &Request<'a>, typed: &'a str) -> Option<Self> {
        let typed = typed.trim();
        if !typed.is_empty() {
            return Some(Self::Typed(typed));
        }
        request
            .selection
            .filter(|selection| !selection.trim().is_empty())
            .map(Self::Selection)
    }

    /// The text itself.
    pub(crate) fn text(self) -> &'a str {
        match self {
            Self::Typed(text) | Self::Selection(text) => text,
        }
    }

    /// `what`, said of the selection when that is what it works on.
    pub(crate) fn describe(self, what: &str) -> String {
        match self {
            Self::Typed(_) => what.to_owned(),
            Self::Selection(_) => format!("{what} · selection"),
        }
    }
}

/// `text` as a count, when it is a whole number of at most `most`.
pub(crate) fn count(text: &str, most: usize) -> Option<usize> {
    text.trim()
        .parse::<usize>()
        .ok()
        .filter(|count| (1..=most).contains(count))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(selection: Option<&'static str>) -> Request<'static> {
        Request {
            text: "",
            selection,
            forced: false,
            now_ms: 0,
        }
    }

    #[test]
    fn a_word_splits_from_the_rest() {
        assert_eq!(split_word("uuid  v7 3"), ("uuid", "v7 3"));
        assert_eq!(split_word("  uuid "), ("uuid", ""));
        assert_eq!(split_word(""), ("", ""));
    }

    #[test]
    fn a_keyword_matches_in_any_case_and_leaves_the_rest() {
        assert_eq!(after_keyword("UUID v7", &["uuid", "guid"]), Some("v7"));
        assert_eq!(after_keyword("guid", &["uuid", "guid"]), Some(""));
        assert_eq!(after_keyword("uuids", &["uuid"]), None);
        assert_eq!(after_keyword("", &["uuid"]), None);
    }

    #[test]
    fn typed_text_comes_before_the_selection() {
        let request = request(Some("picked"));
        assert_eq!(Input::of(&request, " typed "), Some(Input::Typed("typed")));
        assert_eq!(Input::of(&request, ""), Some(Input::Selection("picked")));
        assert_eq!(Input::of(&self::request(None), ""), None);
        assert_eq!(Input::of(&self::request(Some("  ")), ""), None);
    }

    #[test]
    fn the_selection_is_named_in_the_detail() {
        assert_eq!(Input::Typed("x").describe("Base64"), "Base64");
        assert_eq!(
            Input::Selection("x").describe("Base64"),
            "Base64 · selection"
        );
    }

    #[test]
    fn a_count_is_a_whole_number_in_range() {
        assert_eq!(count("5", 10), Some(5));
        assert_eq!(count("0", 10), None);
        assert_eq!(count("11", 10), None);
        assert_eq!(count("x", 10), None);
    }
}
