//! The items of the completion list on show, kept to be resolved: asked of
//! the server once, one at a time, when they are selected, and remembered for
//! as long as the list lasts.
//!
//! Which answers still matter is decided here. A new list makes the keys of
//! the old one stale, an answer for another editor's list is stale, and an
//! item being asked about is not asked again.

use std::collections::HashMap;

use ropey::Rope;
use vireo_editor_core::Edit;
use vireo_editor_view::ResolvedCompletion;
use vireo_lsp::PositionEncoding;
use vireo_lsp::lsp_types::CompletionItem;
use vireo_ui::gpui::EntityId;

use super::{completion_docs, detail_of};
use crate::workspace::lsp::lsp_range_to_offsets;

/// What there is to do for an item that was selected.
#[derive(Debug, PartialEq)]
pub(in crate::workspace) enum Step {
    /// Ask the server for it.
    Ask(Box<CompletionItem>),
    /// It was answered before.
    Known(ResolvedCompletion),
    /// It is being asked for: the answer is on its way.
    Waiting,
    /// It is not part of the list on show, which was replaced or closed.
    Stale,
}

/// The list on show.
struct List {
    editor: EntityId,
    /// The text the list was asked for, which the items' ranges are in.
    rope: Rope,
    encoding: PositionEncoding,
    /// The items the server sent, by key.
    items: HashMap<u64, CompletionItem>,
    /// What was resolved, by key.
    answered: HashMap<u64, ResolvedCompletion>,
    /// The item being asked about.
    asking: Option<u64>,
}

/// The resolving of the items of the list on show.
#[derive(Default)]
pub(in crate::workspace) struct Resolver {
    list: Option<List>,
    /// The key of the next item; keys are never used twice.
    next: u64,
}

impl Resolver {
    /// Keeps `items` of a new list for `editor`, as shown in `rope`, in place
    /// of the last one. Returns the key of the first; the others follow in
    /// order. Without items nothing can be resolved.
    pub fn start(
        &mut self,
        editor: EntityId,
        rope: Rope,
        encoding: PositionEncoding,
        items: Vec<CompletionItem>,
    ) -> u64 {
        let first = self.next;
        self.next += items.len() as u64;
        self.list = Some(List {
            editor,
            rope,
            encoding,
            items: (first..).zip(items).collect(),
            answered: HashMap::new(),
            asking: None,
        });
        first
    }

    /// What to do now that the item `key` of `editor`'s list is wanted. An
    /// item asked for becomes the one being asked about; the one before it is
    /// no longer waited for.
    pub fn begin(&mut self, editor: EntityId, key: u64) -> Step {
        let Some(list) = self.list.as_mut().filter(|list| list.editor == editor) else {
            return Step::Stale;
        };
        if let Some(known) = list.answered.get(&key) {
            return Step::Known(known.clone());
        }
        if list.asking == Some(key) {
            return Step::Waiting;
        }
        let Some(item) = list.items.get(&key) else {
            return Step::Stale;
        };
        list.asking = Some(key);
        Step::Ask(Box::new(item.clone()))
    }

    /// Takes the server's answer for the item `key`; `None` when it failed.
    /// Returns what the view should take in, or `None` when the answer is
    /// stale. A failed item counts as answered, with nothing new, so it is
    /// not asked for again.
    pub fn finish(
        &mut self,
        editor: EntityId,
        key: u64,
        answer: Option<CompletionItem>,
    ) -> Option<ResolvedCompletion> {
        let list = self.list.as_mut().filter(|list| list.editor == editor)?;
        list.items.contains_key(&key).then_some(())?;
        if list.asking == Some(key) {
            list.asking = None;
        }
        let resolved = answer
            .map(|item| resolved_from(item, &list.rope, list.encoding))
            .unwrap_or_default();
        list.answered.insert(key, resolved.clone());
        Some(resolved)
    }
}

/// What a resolved item says that the list did not.
pub(super) fn resolved_from(
    item: CompletionItem,
    rope: &Rope,
    encoding: PositionEncoding,
) -> ResolvedCompletion {
    ResolvedCompletion {
        detail: detail_of(&item),
        additional_edits: additional_edits(&item, rope, encoding),
        documentation: item.documentation.map(completion_docs),
    }
}

/// The edits an item asks to make along with its text.
pub(super) fn additional_edits(
    item: &CompletionItem,
    rope: &Rope,
    encoding: PositionEncoding,
) -> Vec<Edit> {
    item.additional_text_edits
        .iter()
        .flatten()
        .map(|edit| Edit {
            range: lsp_range_to_offsets(rope, edit.range, encoding),
            text: edit.new_text.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use vireo_lsp::lsp_types::{
        Documentation, MarkupContent, MarkupKind, Position, Range, TextEdit,
    };

    use super::*;
    use vireo_editor_view::CompletionDocs;

    const EDITOR: u64 = 1;

    fn editor(id: u64) -> EntityId {
        EntityId::from(id)
    }

    fn items(labels: &[&str]) -> Vec<CompletionItem> {
        labels
            .iter()
            .map(|label| CompletionItem {
                label: (*label).to_owned(),
                ..CompletionItem::default()
            })
            .collect()
    }

    fn with_items(labels: &[&str]) -> (Resolver, u64) {
        let mut resolver = Resolver::default();
        let first = resolver.start(
            editor(EDITOR),
            Rope::from_str("fn main() {}\n"),
            PositionEncoding::Utf16,
            items(labels),
        );
        (resolver, first)
    }

    fn label(step: &Step) -> Option<&str> {
        match step {
            Step::Ask(item) => Some(&item.label),
            _ => None,
        }
    }

    fn answer(detail: &str) -> CompletionItem {
        CompletionItem {
            detail: Some(detail.to_owned()),
            ..CompletionItem::default()
        }
    }

    #[test]
    fn items_are_numbered_in_order_and_keys_are_never_reused() {
        let (mut resolver, first) = with_items(&["a", "b", "c"]);
        assert_eq!(label(&resolver.begin(editor(EDITOR), first)), Some("a"));
        assert_eq!(label(&resolver.begin(editor(EDITOR), first + 2)), Some("c"));
        let second = resolver.start(
            editor(EDITOR),
            Rope::new(),
            PositionEncoding::Utf16,
            items(&["d"]),
        );
        assert_eq!(second, first + 3);
    }

    #[test]
    fn a_new_list_makes_the_old_keys_stale() {
        let (mut resolver, first) = with_items(&["a", "b"]);
        resolver.start(
            editor(EDITOR),
            Rope::new(),
            PositionEncoding::Utf16,
            items(&["c"]),
        );
        assert_eq!(resolver.begin(editor(EDITOR), first), Step::Stale);
        // A late answer for the old list is dropped.
        assert_eq!(
            resolver.finish(editor(EDITOR), first, Some(answer("late"))),
            None
        );
    }

    #[test]
    fn another_editors_keys_do_not_match() {
        let (mut resolver, first) = with_items(&["a"]);
        assert_eq!(resolver.begin(editor(2), first), Step::Stale);
        assert_eq!(resolver.finish(editor(2), first, Some(answer("x"))), None);
        // The list itself is untouched.
        assert_eq!(label(&resolver.begin(editor(EDITOR), first)), Some("a"));
    }

    #[test]
    fn an_item_is_asked_once_and_then_answered_from_what_was_kept() {
        let (mut resolver, first) = with_items(&["a"]);
        assert_eq!(label(&resolver.begin(editor(EDITOR), first)), Some("a"));
        // The answer is on its way: asking again would only repeat it.
        assert_eq!(resolver.begin(editor(EDITOR), first), Step::Waiting);
        let reply = resolver
            .finish(editor(EDITOR), first, Some(answer("fn a()")))
            .expect("fresh");
        assert_eq!(reply.detail.as_deref(), Some("fn a()"));
        assert_eq!(resolver.begin(editor(EDITOR), first), Step::Known(reply));
    }

    #[test]
    fn selecting_another_item_stops_waiting_for_the_first() {
        let (mut resolver, first) = with_items(&["a", "b"]);
        assert_eq!(label(&resolver.begin(editor(EDITOR), first)), Some("a"));
        assert_eq!(label(&resolver.begin(editor(EDITOR), first + 1)), Some("b"));
        // The first is no longer the one being asked about, so selecting it
        // again asks again.
        assert_eq!(label(&resolver.begin(editor(EDITOR), first)), Some("a"));
        // An answer that still arrives for an item of the list is kept.
        let reply = resolver
            .finish(editor(EDITOR), first + 1, Some(answer("fn b()")))
            .expect("still in the list");
        assert_eq!(reply.detail.as_deref(), Some("fn b()"));
        assert!(matches!(
            resolver.begin(editor(EDITOR), first + 1),
            Step::Known(_)
        ));
        // And finishing one does not end the wait for another.
        assert_eq!(resolver.begin(editor(EDITOR), first), Step::Waiting);
    }

    #[test]
    fn a_failed_item_is_not_asked_again() {
        let (mut resolver, first) = with_items(&["a"]);
        resolver.begin(editor(EDITOR), first);
        let reply = resolver.finish(editor(EDITOR), first, None).expect("fresh");
        assert_eq!(reply, ResolvedCompletion::default());
        assert_eq!(
            resolver.begin(editor(EDITOR), first),
            Step::Known(ResolvedCompletion::default())
        );
    }

    #[test]
    fn keys_beyond_the_list_are_stale() {
        let (mut resolver, first) = with_items(&["a"]);
        assert_eq!(resolver.begin(editor(EDITOR), first + 1), Step::Stale);
        assert_eq!(resolver.finish(editor(EDITOR), first + 1, None), None);
    }

    #[test]
    fn a_resolved_item_gives_its_detail_docs_and_edits_in_offsets() {
        // The import goes on the first line; UTF-16 columns count the emoji twice.
        let rope = Rope::from_str("// 😀\nfn main() {}\n");
        let item = CompletionItem {
            label: "HashMap".to_owned(),
            detail: Some("struct HashMap".to_owned()),
            documentation: Some(Documentation::MarkupContent(MarkupContent {
                kind: MarkupKind::Markdown,
                value: "A map.".to_owned(),
            })),
            additional_text_edits: Some(vec![TextEdit {
                range: Range::new(Position::new(0, 5), Position::new(0, 5)),
                new_text: "\nuse std::collections::HashMap;".to_owned(),
            }]),
            ..CompletionItem::default()
        };
        let resolved = resolved_from(item, &rope, PositionEncoding::Utf16);
        assert_eq!(resolved.detail.as_deref(), Some("struct HashMap"));
        assert_eq!(
            resolved.documentation,
            Some(CompletionDocs::Markdown("A map.".to_owned()))
        );
        assert_eq!(
            resolved.additional_edits,
            [Edit {
                // "// " is 3 bytes and the emoji 4.
                range: 7..7,
                text: "\nuse std::collections::HashMap;".to_owned()
            }]
        );
    }

    #[test]
    fn an_item_with_nothing_more_resolves_to_nothing() {
        let rope = Rope::new();
        let resolved = resolved_from(CompletionItem::default(), &rope, PositionEncoding::Utf16);
        assert_eq!(resolved, ResolvedCompletion::default());
    }
}
