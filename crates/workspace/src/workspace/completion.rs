//! Completion from language servers: asking for the items under the cursor
//! and turning what the server answers into what the editor's menu shows.

use ropey::Rope;
use vireo_editor_view::{Completion, CompletionDocs, CompletionKind, EditorView};
use vireo_lsp::lsp_types::{
    self, CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation,
};
use vireo_lsp::{PositionEncoding, expand_snippet};
use vireo_ui::gpui::{Context, Entity, Window};

use super::Workspace;
use super::lsp::lsp_range_to_offsets;

/// What the menu draws for a kind of item the server named.
fn completion_kind(kind: Option<CompletionItemKind>) -> CompletionKind {
    match kind {
        Some(
            CompletionItemKind::FUNCTION
            | CompletionItemKind::METHOD
            | CompletionItemKind::CONSTRUCTOR,
        ) => CompletionKind::Function,
        Some(
            CompletionItemKind::CLASS
            | CompletionItemKind::STRUCT
            | CompletionItemKind::ENUM
            | CompletionItemKind::INTERFACE
            | CompletionItemKind::TYPE_PARAMETER,
        ) => CompletionKind::Type,
        Some(CompletionItemKind::MODULE) => CompletionKind::Module,
        Some(CompletionItemKind::FIELD | CompletionItemKind::PROPERTY) => CompletionKind::Property,
        Some(CompletionItemKind::VARIABLE) => CompletionKind::Variable,
        Some(
            CompletionItemKind::CONSTANT
            | CompletionItemKind::ENUM_MEMBER
            | CompletionItemKind::VALUE,
        ) => CompletionKind::Constant,
        Some(CompletionItemKind::KEYWORD) => CompletionKind::Keyword,
        _ => CompletionKind::Other,
    }
}

/// What a server wrote about an item: plain text, or text with a markup kind.
fn completion_docs(documentation: Documentation) -> CompletionDocs {
    match documentation {
        Documentation::String(text) => CompletionDocs::Plain(text),
        Documentation::MarkupContent(markup) => match markup.kind {
            lsp_types::MarkupKind::Markdown => CompletionDocs::Markdown(markup.value),
            lsp_types::MarkupKind::PlainText => CompletionDocs::Plain(markup.value),
        },
    }
}

/// Where a request was made and in what text, which the answer is read in.
struct Request<'a> {
    rope: &'a Rope,
    encoding: PositionEncoding,
    /// The cursor.
    offset: usize,
    /// Where the word before the cursor starts.
    word_start: usize,
}

impl Request<'_> {
    /// The item as the menu shows it, with the text the server sorts it by.
    fn completion(&self, item: CompletionItem) -> (String, Completion) {
        let (insert_text, replace) = match item.text_edit {
            Some(CompletionTextEdit::Edit(edit)) => (
                edit.new_text,
                lsp_range_to_offsets(self.rope, edit.range, self.encoding),
            ),
            Some(CompletionTextEdit::InsertAndReplace(edit)) => (
                edit.new_text,
                lsp_range_to_offsets(self.rope, edit.insert, self.encoding),
            ),
            None => (
                item.insert_text
                    .clone()
                    .unwrap_or_else(|| item.label.clone()),
                self.word_start..self.offset,
            ),
        };
        // Snippets insert their default text with the first placeholder
        // selected.
        let (insert_text, tab_stops) =
            if item.insert_text_format == Some(lsp_types::InsertTextFormat::SNIPPET) {
                expand_snippet(&insert_text)
            } else {
                (insert_text, Vec::new())
            };
        let detail = item
            .label_details
            .as_ref()
            .and_then(|details| details.detail.clone().or(details.description.clone()))
            .or(item.detail.clone());
        let sort = item.sort_text.clone().unwrap_or_else(|| item.label.clone());
        let completion = Completion {
            filter_text: item.filter_text.unwrap_or_else(|| item.label.clone()),
            label: item.label,
            detail: detail.map(|detail| detail.trim().to_owned()),
            documentation: item.documentation.map(completion_docs),
            kind: completion_kind(item.kind),
            insert_text,
            replace,
            tab_stops,
        };
        (sort, completion)
    }
}

impl Workspace {
    pub(super) fn lsp_complete(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        trigger: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.lsp_changed(editor, cx);
        let Some((path, server)) = self.document_server(editor) else {
            return;
        };
        if let Some(trigger) = trigger {
            let triggers = server
                .capabilities()
                .and_then(|capabilities| capabilities.completion_provider.as_ref())
                .and_then(|provider| provider.trigger_characters.clone())
                .unwrap_or_default();
            if !triggers.iter().any(|t| t.starts_with(trigger)) {
                return;
            }
        }
        let buffer = editor.read(cx).editor().buffer();
        let rope = buffer.rope().clone();
        let point = buffer.offset_to_point(offset);
        let encoding = server.position_encoding();
        let request = server.completion(&path, &rope, point, trigger);
        let editor = editor.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(result) = request.await else {
                return;
            };
            let word_start = {
                let mut start = offset;
                let mut chars = rope.chars_at(rope.byte_to_char(offset)).reversed();
                while let Some(c) = chars.next()
                    && (c.is_alphanumeric() || c == '_')
                {
                    start -= c.len_utf8();
                }
                start
            };
            let request = Request {
                rope: &rope,
                encoding,
                offset,
                word_start,
            };
            let mut items: Vec<(String, Completion)> = result
                .items
                .into_iter()
                .map(|item| request.completion(item))
                .collect();
            items.sort_by(|a, b| a.0.cmp(&b.0));
            let items = items.into_iter().map(|(_, item)| item).collect();
            editor.update(cx, |view, cx| view.show_completions(items, cx));
        })
        .detach();
    }
}
