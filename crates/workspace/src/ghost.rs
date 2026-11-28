//! The rest of what is being typed, drawn faint after the caret of a palette's field: Tab or
//! Right at the end of the text types it. What the rest is depends on the palette; the help
//! with the text and with the field is shared by all of them.

use vireo_ui::gpui::component::input::InputState;
use vireo_ui::gpui::{AppContext, Entity};

/// The rest of `candidate` after `typed`, when `candidate` begins with it,
/// letters of either case alike. Nothing when `typed` is not a start of it,
/// or is all of it, or is nothing.
pub(crate) fn rest(typed: &str, candidate: &str) -> Option<String> {
    let typed = typed.trim_start();
    if typed.is_empty() {
        return None;
    }
    let mut wanted = candidate.chars();
    for letter in typed.chars() {
        if !same_letter(letter, wanted.next()?) {
            return None;
        }
    }
    let rest = wanted.as_str();
    (!rest.is_empty()).then(|| rest.to_owned())
}

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// The rest of the first of `candidates` that `typed` begins.
pub(crate) fn complete<'a>(
    typed: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<String> {
    candidates
        .into_iter()
        .find_map(|candidate| rest(typed, candidate))
}

/// Draws `rest` after the caret of `input`, or takes away what was drawn when there is none.
pub(crate) fn show(input: &Entity<InputState>, rest: Option<String>, cx: &mut impl AppContext) {
    input.update(cx, |input, cx| input.set_ghost(rest.map(Into::into), cx));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_after_the_typed_start_is_the_rest() {
        assert_eq!(rest("pass", "password 20").as_deref(), Some("word 20"));
        assert_eq!(rest("password", "password 20").as_deref(), Some(" 20"));
        assert_eq!(rest("password ", "password 20").as_deref(), Some("20"));
    }

    #[test]
    fn the_case_of_the_letters_does_not_matter_and_the_rest_keeps_its_own() {
        assert_eq!(rest("SAV", "Save All").as_deref(), Some("e All"));
        assert_eq!(rest("sav", "SAVE").as_deref(), Some("E"));
        assert_eq!(rest("ÉCO", "école").as_deref(), Some("le"));
    }

    #[test]
    fn nothing_is_left_when_the_text_is_not_a_start_or_is_all_of_it() {
        assert_eq!(rest("pas", "save"), None);
        assert_eq!(rest("save all!", "save all"), None);
        assert_eq!(rest("save", "save"), None);
        assert_eq!(rest("", "save"), None);
        assert_eq!(rest("   ", "save"), None);
        // A letter inside is not a start.
        assert_eq!(rest("ave", "save"), None);
    }

    #[test]
    fn spaces_before_the_text_are_left_where_they_are() {
        assert_eq!(rest("  pas", "password 20").as_deref(), Some("sword 20"));
    }

    #[test]
    fn the_first_candidate_that_is_begun_gives_the_rest() {
        let candidates = ["Dark", "Solarized Light", "Solarized Dark"];
        assert_eq!(complete("sol", candidates).as_deref(), Some("arized Light"));
        assert_eq!(complete("solarized d", candidates).as_deref(), Some("ark"));
        assert_eq!(complete("light", candidates), None);
        assert_eq!(complete("", candidates), None);
    }
}
