//! The one question Vireo asks before it lets go of work that was not saved:
//! a file, a request, anything a tab holds. A single item is offered "Save"
//! and "Don't Save"; several are listed and offered "Save All" and
//! "Discard All". Enter saves, Escape cancels and Tab walks the buttons,
//! because the card is the [`confirm`](crate::confirm) dialog.
//!
//! ```ignore
//! let verdict = unsaved::ask(window, cx, vec![Unsaved::file("main.rs")]);
//! cx.spawn_in(window, async move |this, cx| match verdict.await {
//!     Verdict::Save => { /* write, then close */ }
//!     Verdict::Discard => { /* close */ }
//!     Verdict::Cancel => {}
//! })
//! .detach();
//! ```

use gpui_kit::{App, SharedString, Task, Window};

use crate::confirm::{Choice, Prompt, confirm};

/// What kind of thing has unsaved changes, which words the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noun {
    /// A document of the editor.
    File,
    /// A request of the HTTP client.
    Request,
}

impl Noun {
    /// What several of them are called.
    fn plural(self) -> &'static str {
        match self {
            Self::File => "files",
            Self::Request => "requests",
        }
    }
}

/// Something that holds changes nobody has saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsaved {
    name: SharedString,
    noun: Noun,
}

impl Unsaved {
    /// The unsaved changes of the document called `name`.
    pub fn file(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            noun: Noun::File,
        }
    }

    /// The unsaved changes of the request called `name`.
    pub fn request(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            noun: Noun::Request,
        }
    }
}

/// What the user decided to do with the changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Write them down, then go on.
    Save,
    /// Give them up and go on.
    Discard,
    /// Do nothing at all: stay where things are. Escape, a click outside the
    /// card and a closed window say this too.
    Cancel,
}

impl From<Choice> for Verdict {
    fn from(choice: Choice) -> Self {
        match choice {
            Choice::Primary => Self::Save,
            Choice::Secondary => Self::Discard,
            Choice::Cancel => Self::Cancel,
        }
    }
}

/// What the items are called together: "files" when all are files, and
/// "items" when the kinds are mixed.
fn plural(items: &[Unsaved]) -> &'static str {
    match items.split_first() {
        Some((first, rest)) if rest.iter().all(|item| item.noun == first.noun) => {
            first.noun.plural()
        }
        _ => "items",
    }
}

/// The question for `items`: one is named in the title, several are listed
/// under it.
pub fn prompt(items: &[Unsaved]) -> Prompt {
    let message = "Your changes will be lost if you don't save them.";
    match items {
        [only] => Prompt::new(format!(
            "Do you want to save the changes you made to {}?",
            only.name
        ))
        .message(message)
        .primary("Save")
        .secondary("Don't Save"),
        _ => Prompt::new(format!(
            "Do you want to save the changes to the following {} {}?",
            items.len(),
            plural(items)
        ))
        .message(message)
        .items(items.iter().map(|item| item.name.clone()))
        .primary("Save All")
        .secondary("Discard All"),
    }
}

/// Asks what to do with the unsaved `items`, which are at least one.
///
/// The task resolves with [`Verdict::Cancel`] when the dialog goes away
/// without an answer, so that nothing waits for good and nothing is lost.
pub fn ask(window: &mut Window, cx: &mut App, items: &[Unsaved]) -> Task<Verdict> {
    let answer = confirm(window, cx, prompt(items));
    cx.spawn(async move |_| Verdict::from(answer.await.choice))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(items: &[Unsaved]) -> String {
        format!("{:?}", prompt(items))
    }

    #[test]
    fn the_buttons_follow_the_choices() {
        assert_eq!(Verdict::from(Choice::Primary), Verdict::Save);
        assert_eq!(Verdict::from(Choice::Secondary), Verdict::Discard);
        assert_eq!(Verdict::from(Choice::Cancel), Verdict::Cancel);
    }

    #[test]
    fn one_item_is_named_and_not_listed() {
        let text = titles(&[Unsaved::file("main.rs")]);
        assert!(text.contains("changes you made to main.rs?"), "{text}");
        assert!(text.contains("\"Save\""), "{text}");
        assert!(text.contains("\"Don't Save\""), "{text}");
        assert!(text.contains("items: []"), "{text}");
    }

    #[test]
    fn several_items_are_listed_and_saved_or_discarded_together() {
        let text = titles(&[Unsaved::file("a.rs"), Unsaved::file("b.rs")]);
        assert!(text.contains("following 2 files?"), "{text}");
        assert!(text.contains("\"Save All\""), "{text}");
        assert!(text.contains("\"Discard All\""), "{text}");
        assert!(text.contains("a.rs") && text.contains("b.rs"), "{text}");
    }

    #[test]
    fn the_kind_of_the_items_words_the_title() {
        let requests = [Unsaved::request("list"), Unsaved::request("get")];
        assert_eq!(plural(&requests), "requests");
        let mixed = [Unsaved::file("a.rs"), Unsaved::request("get")];
        assert_eq!(plural(&mixed), "items");
        assert!(titles(&mixed).contains("following 2 items?"));
    }

    #[test]
    fn a_request_is_asked_about_like_a_file() {
        let text = titles(&[Unsaved::request("get users")]);
        assert!(text.contains("changes you made to get users?"), "{text}");
    }
}
