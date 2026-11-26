//! The rest of what is being typed, as the picker guesses it: the name of
//! the command the typed letters begin, or the request of the tool whose
//! keyword they begin. It is drawn faint after the caret, and Tab or Right at
//! the end of the text types it.

use super::list::{Hit, Target};

/// How many hits are looked at for one that the typed text begins.
const LOOKED_AT: usize = 16;

/// The rest of `candidate` after `typed`, when `candidate` begins with it,
/// letters of either case alike. Nothing when `typed` is not a start of it,
/// or is all of it, or is nothing.
pub(super) fn rest(typed: &str, candidate: &str) -> Option<String> {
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

/// What `hit` could be typed as: the whole name of a command, with its
/// category before it and without, and the request a tool answers to.
fn candidates(hit: &Hit) -> Vec<String> {
    match &hit.target {
        Target::Command(_) => {
            let named = hit
                .tag
                .as_ref()
                .map(|category| format!("{category}: {}", hit.label));
            named
                .into_iter()
                .chain(std::iter::once(hit.label.to_string()))
                .collect()
        }
        // What fills the box is `= request` for tools asked for with `=`.
        Target::Fill(text) => {
            vec![text.strip_prefix("= ").unwrap_or(text).to_owned()]
        }
        _ => Vec::new(),
    }
}

/// The fewest letters typed before what was asked of a tool before is
/// suggested: one letter begins too many things.
const LEAST_LETTERS: usize = 2;

/// The completion of `typed`: what the tools were asked before that it
/// begins, the user's own way first, then what the hit the selection rests
/// on offers, if anything, then the other hits in the order listed.
pub(super) fn ghost<'a>(
    typed: &str,
    asked_before: &[String],
    selected: Option<&'a Hit>,
    hits: impl Iterator<Item = &'a Hit>,
) -> Option<String> {
    let asked_before = if typed.trim_start().chars().count() >= LEAST_LETTERS {
        asked_before
    } else {
        &[]
    };
    asked_before
        .iter()
        .cloned()
        .chain(
            selected
                .into_iter()
                .chain(hits.take(LOOKED_AT))
                .flat_map(candidates),
        )
        .find_map(|candidate| rest(typed, &candidate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::go_to::entries::CommandId;
    use vireo_ui::gpui::assets::IconName;

    fn command(category: Option<&str>, name: &str) -> Hit {
        Hit {
            tag: category.map(|category| category.to_owned().into()),
            ..Hit::new(
                Target::Command(CommandId::Builtin("x")),
                IconName::Info,
                name.to_owned(),
                "",
            )
        }
    }

    fn fill(text: &str) -> Hit {
        Hit::new(
            Target::Fill(text.to_owned().into()),
            IconName::Info,
            "Tool",
            "",
        )
    }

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
    fn a_command_offers_its_name_with_or_without_its_category() {
        let save = command(Some("File"), "Save");
        assert_eq!(
            ghost("sav", &[], None, [&save].into_iter()).as_deref(),
            Some("e")
        );
        assert_eq!(
            ghost("file: s", &[], None, [&save].into_iter()).as_deref(),
            Some("ave")
        );
        assert_eq!(ghost("zzz", &[], None, [&save].into_iter()), None);
    }

    #[test]
    fn a_tool_offers_the_request_of_its_example() {
        let password = fill("password 20");
        assert_eq!(
            ghost("pass", &[], None, [&password].into_iter()).as_deref(),
            Some("word 20")
        );
        // Asked for with `=`, the request is what follows it.
        let asked = fill("= uuid v7");
        assert_eq!(
            ghost("uu", &[], None, [&asked].into_iter()).as_deref(),
            Some("id v7")
        );
    }

    #[test]
    fn the_selected_hit_is_asked_first_then_the_others_in_order() {
        let (first, second) = (command(None, "Save"), command(None, "Save As"));
        assert_eq!(
            ghost("sa", &[], None, [&first, &second].into_iter()).as_deref(),
            Some("ve")
        );
        assert_eq!(
            ghost("sa", &[], Some(&second), [&first, &second].into_iter()).as_deref(),
            Some("ve As")
        );
        // A selection with nothing to offer leaves it to the others.
        let file = Hit::new(
            Target::File {
                path: "x".into(),
                jump: None,
            },
            IconName::File,
            "save.txt",
            "",
        );
        assert_eq!(
            ghost("sa", &[], Some(&file), [&first].into_iter()).as_deref(),
            Some("ve")
        );
    }

    #[test]
    fn what_a_tool_was_asked_before_comes_before_its_example() {
        let password = fill("password 20");
        let before = ["password 8".to_owned(), "uuid v7".to_owned()];
        assert_eq!(
            ghost("pass", &before, None, [&password].into_iter()).as_deref(),
            Some("word 8")
        );
        // Another word, or one that is not begun by any, leaves it be.
        assert_eq!(
            ghost("uu", &before, None, [].into_iter()).as_deref(),
            Some("id v7")
        );
        assert_eq!(
            ghost("pas", &[], None, [&password].into_iter()).as_deref(),
            Some("sword 20")
        );
        assert_eq!(ghost("zz", &before, None, [].into_iter()), None);
    }

    #[test]
    fn one_letter_does_not_bring_back_what_was_asked_before() {
        let before = ["password 8".to_owned()];
        assert_eq!(ghost("p", &before, None, [].into_iter()), None);
        assert_eq!(
            ghost("pa", &before, None, [].into_iter()).as_deref(),
            Some("ssword 8")
        );
    }

    #[test]
    fn only_the_first_hits_are_looked_at() {
        let others: Vec<Hit> = (0..LOOKED_AT).map(|_| command(None, "Other")).collect();
        let late = command(None, "Save");
        let all = others.iter().chain([&late]);
        assert_eq!(ghost("sav", &[], None, all), None);
    }

    #[test]
    fn what_cannot_be_typed_offers_nothing() {
        let file = Hit::new(
            Target::File {
                path: "x".into(),
                jump: None,
            },
            IconName::File,
            "save.txt",
            "",
        );
        assert_eq!(ghost("sav", &[], None, [&file].into_iter()), None);
    }
}
