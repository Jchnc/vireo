//! Completion items that a language server fills in when asked: the
//! documentation, the detail and the edits that go with the item, such as an
//! import. The view tells which item is selected and takes the answer; the
//! window around it does the asking.

use std::time::Duration;

use vireo_editor_core::Edit;
use vireo_ui::gpui::{Context, Window};

use super::{Completion, CompletionDocs};
use crate::view::{EditorEvent, EditorView};

/// How long an accepted item waits for the answer about it before it goes in
/// as it is.
const ACCEPT_WAIT: Duration = Duration::from_millis(1500);

/// What a server filled in about an item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedCompletion {
    /// A better detail, such as the whole signature.
    pub detail: Option<String>,
    /// What the item does.
    pub documentation: Option<CompletionDocs>,
    /// Edits to make along with the item's text, such as adding an import.
    pub additional_edits: Vec<Edit>,
}

impl Completion {
    /// Takes in what was resolved. Only what the answer has replaces what
    /// the item had.
    fn apply(&mut self, resolved: ResolvedCompletion) {
        self.resolve = None;
        let detail = resolved.detail.map(|detail| detail.trim().to_owned());
        if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
            self.detail = Some(detail);
        }
        if resolved.documentation.is_some() {
            self.documentation = resolved.documentation;
        }
        if !resolved.additional_edits.is_empty() {
            self.additional_edits = resolved.additional_edits;
        }
    }
}

impl EditorView {
    /// Asks for the selected item to be resolved, once for as long as it
    /// stays selected, unless `immediate`, which says an answer is wanted
    /// now rather than when the selection has rested.
    pub(crate) fn request_resolve(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let Some(menu) = self.features.menu.as_mut() else {
            return;
        };
        let Some(key) = menu.selected_item().and_then(|item| item.resolve) else {
            return;
        };
        if immediate || menu.requested != Some(key) {
            menu.requested = Some(key);
            cx.emit(EditorEvent::CompletionResolveRequested { key, immediate });
        }
    }

    /// Takes in what the server resolved about the item that asked with
    /// `key`; `None` when it could not. An item that was accepted while
    /// waiting goes in now.
    pub fn resolve_completion(
        &mut self,
        key: u64,
        resolved: Option<ResolvedCompletion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.features.menu.as_mut() else {
            return;
        };
        if let Some(item) = menu.items.iter_mut().find(|item| item.resolve == Some(key)) {
            match resolved {
                Some(resolved) => item.apply(resolved),
                None => item.resolve = None,
            }
        }
        if menu
            .pending
            .as_ref()
            .is_some_and(|(waiting, _)| *waiting == key)
        {
            menu.pending = None;
            self.accept_completion(window, cx);
        } else {
            cx.notify();
        }
    }

    /// Whether accepting the selected item must wait for the server, which is
    /// asked for the item at once. Accepting again does not ask again; the
    /// item goes in when the answer comes, or after a short while without.
    pub(super) fn wait_for_resolve(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.features.menu.as_mut() else {
            return false;
        };
        let Some(key) = menu.selected_item().and_then(|item| item.resolve) else {
            return false;
        };
        if menu.pending.is_some() {
            return true;
        }
        let deadline = cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(ACCEPT_WAIT).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.resolve_completion(key, None, window, cx);
            });
        });
        menu.pending = Some((key, deadline));
        self.request_resolve(true, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::CompletionKind;

    fn item() -> Completion {
        Completion {
            label: "HashMap".to_owned(),
            detail: Some("struct".to_owned()),
            documentation: Some(CompletionDocs::Plain("old".to_owned())),
            kind: CompletionKind::Type,
            filter_text: "HashMap".to_owned(),
            insert_text: "HashMap".to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: Some(7),
            preselect: false,
        }
    }

    #[test]
    fn what_was_resolved_replaces_what_the_item_had() {
        let mut item = item();
        let import = Edit {
            range: 0..0,
            text: "use std::collections::HashMap;\n".to_owned(),
        };
        item.apply(ResolvedCompletion {
            detail: Some("  pub struct HashMap<K, V>  ".to_owned()),
            documentation: Some(CompletionDocs::Markdown("A hash map.".to_owned())),
            additional_edits: vec![import.clone()],
        });
        assert_eq!(item.detail.as_deref(), Some("pub struct HashMap<K, V>"));
        assert_eq!(
            item.documentation,
            Some(CompletionDocs::Markdown("A hash map.".to_owned()))
        );
        assert_eq!(item.additional_edits, [import]);
        // It is not asked about again.
        assert_eq!(item.resolve, None);
    }

    #[test]
    fn what_the_answer_leaves_out_stays() {
        let mut item = item();
        let edit = Edit {
            range: 1..1,
            text: "x".to_owned(),
        };
        item.additional_edits = vec![edit.clone()];
        item.apply(ResolvedCompletion {
            detail: Some("   ".to_owned()),
            ..ResolvedCompletion::default()
        });
        assert_eq!(item.detail.as_deref(), Some("struct"));
        assert_eq!(
            item.documentation,
            Some(CompletionDocs::Plain("old".to_owned()))
        );
        assert_eq!(item.additional_edits, [edit]);
        assert_eq!(item.resolve, None);
    }
}
