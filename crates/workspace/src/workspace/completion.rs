//! Completion: asking the language server, the providers of extensions and the built-in
//! tables for the items under the cursor, turning what they answer into what the editor's menu
//! shows, and asking the server for more of an item once it is selected.

mod fallback;
mod resolve;

use std::time::Duration;

use ropey::Rope;
use vireo_editor_core::{Edit, Snippet, Variables};
use vireo_editor_view::{Completion, CompletionDocs, CompletionKind, EditorView};
use vireo_extensions::{ItemKind, Provided, ProviderInfo, ProviderKind, Query};
use vireo_language::web::{self, Dialect};
use vireo_lsp::lsp_types::{
    self, CompletionItem, CompletionItemKind, CompletionTextEdit, Documentation,
};
use vireo_lsp::{LanguageServer, PositionEncoding};
use vireo_ui::gpui::{Context, Entity, Task, Window};

use self::resolve::{Resolver, Step, additional_edits};
use super::Workspace;
use super::ext_language::{Answer, GRACE, Round, offset_at, position_at, providers_for};
use super::lsp::lsp_range_to_offsets;
use super::snippets::{arrange, word_start};
use crate::settings::SnippetSuggestions;

/// How long an item stays selected before the server is asked about it, so
/// that moving through the list asks about the item it stops on only.
const RESOLVE_DELAY: Duration = Duration::from_millis(80);

/// What the workspace keeps of the completion on show.
#[derive(Default)]
pub(super) struct CompletionState {
    resolver: Resolver,
    /// The wait before the server is asked about the selected item.
    debounce: Option<Task<()>>,
    /// The question about the item that is being asked about.
    request: Option<Task<()>>,
}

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
        Some(CompletionItemKind::COLOR) => CompletionKind::Color,
        Some(CompletionItemKind::VARIABLE) => CompletionKind::Variable,
        Some(
            CompletionItemKind::CONSTANT
            | CompletionItemKind::ENUM_MEMBER
            | CompletionItemKind::VALUE,
        ) => CompletionKind::Constant,
        Some(CompletionItemKind::KEYWORD) => CompletionKind::Keyword,
        Some(CompletionItemKind::SNIPPET) => CompletionKind::Snippet,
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

/// What is shown beside the label of an item: the detail of its label, such
/// as the parameters, or else its own.
fn detail_of(item: &CompletionItem) -> Option<String> {
    item.label_details
        .as_ref()
        .and_then(|details| details.detail.clone().or(details.description.clone()))
        .or(item.detail.clone())
        .map(|detail| detail.trim().to_owned())
}

/// Whether a snippet among `items` writes what is on the clipboard.
fn mentions_clipboard(items: &[CompletionItem]) -> bool {
    let edit_text = |item: &CompletionItem| match &item.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => Some(edit.new_text.clone()),
        Some(CompletionTextEdit::InsertAndReplace(edit)) => Some(edit.new_text.clone()),
        None => item.insert_text.clone(),
    };
    items.iter().any(|item| {
        item.insert_text_format == Some(lsp_types::InsertTextFormat::SNIPPET)
            && edit_text(item).is_some_and(|text| text.contains("CLIPBOARD"))
    })
}

/// Where a request was made and in what text, which the answer is read in.
struct Request<'a> {
    rope: &'a Rope,
    encoding: PositionEncoding,
    /// The cursor.
    offset: usize,
    /// Where the word before the cursor starts.
    word_start: usize,
    /// What the variables of the snippets stand for.
    variables: &'a Variables,
}

impl Request<'_> {
    /// The item as the menu shows it, with the text the server sorts it by.
    /// `resolve` is the key the item is asked about with, when the server
    /// can say more about it.
    fn completion(&self, item: CompletionItem, resolve: Option<u64>) -> (String, Completion) {
        let (insert_text, replace) = match &item.text_edit {
            Some(CompletionTextEdit::Edit(edit)) => (
                edit.new_text.clone(),
                lsp_range_to_offsets(self.rope, edit.range, self.encoding),
            ),
            Some(CompletionTextEdit::InsertAndReplace(edit)) => (
                edit.new_text.clone(),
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
        let (insert_text, stops) =
            if item.insert_text_format == Some(lsp_types::InsertTextFormat::SNIPPET) {
                let expansion = Snippet::parse(&insert_text).expand_with(self.variables);
                (expansion.text, expansion.stops)
            } else {
                (insert_text, Vec::new())
            };
        let sort = item.sort_text.clone().unwrap_or_else(|| item.label.clone());
        let completion = Completion {
            detail: detail_of(&item),
            additional_edits: additional_edits(&item, self.rope, self.encoding),
            filter_text: item.filter_text.unwrap_or_else(|| item.label.clone()),
            label: item.label,
            documentation: item.documentation.map(completion_docs),
            kind: completion_kind(item.kind),
            insert_text,
            replace,
            stops,
            resolve,
            preselect: item.preselect.unwrap_or(false),
        };
        (sort, completion)
    }
}

/// What the menu draws for a kind of item a provider named.
fn provided_kind(kind: ItemKind) -> CompletionKind {
    match kind {
        ItemKind::Function => CompletionKind::Function,
        ItemKind::Type => CompletionKind::Type,
        ItemKind::Module => CompletionKind::Module,
        ItemKind::Property => CompletionKind::Property,
        ItemKind::Variable => CompletionKind::Variable,
        ItemKind::Constant => CompletionKind::Constant,
        ItemKind::Keyword => CompletionKind::Keyword,
        ItemKind::Snippet => CompletionKind::Snippet,
        ItemKind::Other => CompletionKind::Other,
    }
}

impl Request<'_> {
    /// The item a provider offered as the menu shows it, with the text it is sorted by.
    fn provided(&self, item: vireo_extensions::CompletionItem) -> (String, Completion) {
        let replace = item.replace.map_or(self.word_start..self.offset, |span| {
            offset_at(self.rope, span.from)..offset_at(self.rope, span.to)
        });
        let written = item.insert.unwrap_or_else(|| item.label.clone());
        let (insert_text, stops) = if item.snippet {
            let expansion = Snippet::parse(&written).expand_with(self.variables);
            (expansion.text, expansion.stops)
        } else {
            (written, Vec::new())
        };
        let sort = item.sort.unwrap_or_else(|| item.label.clone());
        let completion = Completion {
            detail: item.detail,
            additional_edits: item
                .edits
                .iter()
                .map(|edit| Edit {
                    range: offset_at(self.rope, edit.start)..offset_at(self.rope, edit.end),
                    text: edit.text.clone(),
                })
                .collect(),
            filter_text: item.filter.unwrap_or_else(|| item.label.clone()),
            label: item.label,
            documentation: item.docs.map(CompletionDocs::Markdown),
            kind: provided_kind(item.kind),
            insert_text,
            replace,
            stops,
            resolve: None,
            preselect: item.preselect,
        };
        (sort, completion)
    }
}

/// What the menu draws for a kind of suggestion the built-in tables made.
fn web_kind(kind: web::Kind) -> CompletionKind {
    match kind {
        web::Kind::Property | web::Kind::Attribute => CompletionKind::Property,
        web::Kind::Color => CompletionKind::Color,
        web::Kind::Value | web::Kind::Unit => CompletionKind::Constant,
        web::Kind::Function | web::Kind::Mixin => CompletionKind::Function,
        web::Kind::Keyword => CompletionKind::Keyword,
        web::Kind::Selector | web::Kind::Tag => CompletionKind::Type,
        web::Kind::Variable => CompletionKind::Variable,
    }
}

impl Request<'_> {
    /// The suggestion of the built-in tables as the menu shows it, with the text it is sorted by.
    fn built_in(&self, suggestion: web::Suggestion) -> (String, Completion) {
        let written = suggestion
            .insert
            .unwrap_or_else(|| suggestion.label.clone());
        let (insert_text, stops) = if suggestion.snippet {
            let expansion = Snippet::parse(&written).expand_with(self.variables);
            (expansion.text, expansion.stops)
        } else {
            (written, Vec::new())
        };
        let completion = Completion {
            detail: suggestion.detail,
            additional_edits: Vec::new(),
            filter_text: suggestion.label.clone(),
            label: suggestion.label,
            documentation: suggestion.documentation.map(CompletionDocs::Markdown),
            kind: web_kind(suggestion.kind),
            insert_text,
            replace: suggestion.replace,
            stops,
            resolve: None,
            preselect: false,
        };
        (suggestion.sort, completion)
    }
}

/// The completion lists the providers answered, and whether any of them is incomplete.
fn provided_lists(answers: Vec<Answer>) -> (Vec<vireo_extensions::CompletionItem>, bool) {
    let mut items = Vec::new();
    let mut incomplete = false;
    for answer in answers {
        if let Provided::Completion(list) = answer.provided {
            incomplete |= list.incomplete;
            items.extend(list.items);
        }
    }
    (items, incomplete)
}

/// Whether a provider is asked after `trigger` was typed, or at any time when nothing was.
fn provider_wants(provider: &ProviderInfo, trigger: Option<char>) -> bool {
    trigger.is_none_or(|trigger| provider.triggers.contains(&trigger))
}

/// Whether the server wants completions asked for after `trigger` was typed.
fn is_trigger(server: &LanguageServer, trigger: char) -> bool {
    server
        .capabilities()
        .and_then(|capabilities| capabilities.completion_provider.as_ref())
        .and_then(|provider| provider.trigger_characters.as_ref())
        .is_some_and(|triggers| triggers.iter().any(|t| t.starts_with(trigger)))
}

/// What the completions are asked of: the snippets, the providers of extensions and the
/// language server of the document with its path.
type Sources = (
    Vec<(String, Completion)>,
    Option<Round>,
    Option<(std::path::PathBuf, std::sync::Arc<LanguageServer>)>,
);

/// Everything the menu lists, to be turned into items off the interface thread.
struct Listing {
    rope: Rope,
    encoding: PositionEncoding,
    /// The cursor.
    offset: usize,
    variables: Variables,
    /// The items of the language server, whose keys count from `first` when `resolvable`.
    server: Vec<CompletionItem>,
    first: u64,
    resolvable: bool,
    provided: Vec<vireo_extensions::CompletionItem>,
    snippets: Vec<(String, Completion)>,
    order: SnippetSuggestions,
    /// The web language whose built-in tables add to what the others answered, and the
    /// character that was typed.
    built_in: Option<(Dialect, Option<char>)>,
}

impl Listing {
    /// The items in the order the menu shows them.
    fn items(self) -> Vec<Completion> {
        let request = Request {
            rope: &self.rope,
            encoding: self.encoding,
            offset: self.offset,
            word_start: word_start(&self.rope, self.offset),
            variables: &self.variables,
        };
        let mut items: Vec<(String, Completion)> = self
            .server
            .into_iter()
            .zip(self.first..)
            .map(|(item, key)| request.completion(item, self.resolvable.then_some(key)))
            .collect();
        items.extend(self.provided.into_iter().map(|item| request.provided(item)));
        if let Some((dialect, trigger)) = self.built_in {
            // What a server also names is its own: it knows the version and the settings of the
            // project.
            let named: std::collections::HashSet<String> = items
                .iter()
                .map(|(_, item)| item.label.trim_end_matches([':', '(']).to_owned())
                .collect();
            let text = self.rope.to_string();
            let suggestions = web::complete(dialect, &text, self.offset, trigger);
            items.extend(
                suggestions
                    .into_iter()
                    .filter(|suggestion| !named.contains(&suggestion.label))
                    .map(|suggestion| request.built_in(suggestion)),
            );
        }
        arrange(items, self.snippets, self.order)
    }
}

impl Workspace {
    /// Offers what completes the word at `offset` in `editor`: the language server's items, those
    /// of the completion providers of extensions, and the snippets of the user and of
    /// extensions. The list is not held back for a provider once the server has answered.
    pub(super) fn lsp_complete(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        trigger: Option<char>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An `@` typed in a note of the scratchpad asks for a file to point at, and what
        // follows it for the rest of the place.
        if self.scratch_mention_complete(editor, offset, trigger, window, cx) {
            return;
        }
        self.lsp_changed(editor, cx);
        let (rope, point) = {
            let buffer = editor.read(cx).editor().buffer();
            (buffer.rope().clone(), buffer.offset_to_point(offset))
        };
        let (snippets, round, server) =
            self.completion_sources(editor, (&rope, offset), trigger, cx);
        let order = self.window_settings.editor.snippet_suggestions;
        let built_in = Self::built_in_dialect(editor, trigger, cx);
        if server.is_none() && round.is_none() && built_in.is_none() {
            let words = Self::fallback_words(editor, &rope, offset, trigger, cx);
            if !snippets.is_empty() || !words.is_empty() {
                let items = arrange(words, snippets, order);
                editor.update(cx, |view, cx| view.show_completions(items, cx));
            }
            return;
        }
        let from_server = server.map(|(path, server)| {
            let encoding = server.position_encoding();
            let resolvable = server.supports_completion_resolve();
            (
                server.completion(&path, &rope, point, trigger),
                encoding,
                resolvable,
            )
        });
        let grace = from_server.is_some().then_some(GRACE);
        let editor = editor.clone();
        let id = editor.entity_id();
        cx.spawn_in(window, async move |this, cx| {
            // A server that fails still leaves the snippets and the providers' items.
            let (answered, encoding, resolvable) = match from_server {
                Some((request, encoding, resolvable)) => {
                    (Some(request.await), encoding, resolvable)
                }
                None => (None, PositionEncoding::Utf16, false),
            };
            let failed = answered.as_ref().is_some_and(Result::is_err);
            let result = answered.and_then(Result::ok).unwrap_or_default();
            let collected = Round::gather(round, grace, cx.background_executor()).await;
            // A new list ends the questions about the last one.
            let kept = if resolvable {
                result.items.clone()
            } else {
                Vec::new()
            };
            let started = this.update(cx, |this, cx| {
                let (provided, incomplete) = provided_lists(collected.into_answers(cx));
                let clipboard = mentions_clipboard(&result.items)
                    || provided.iter().any(|item| {
                        item.snippet
                            && item
                                .insert
                                .as_deref()
                                .is_some_and(|text| text.contains("CLIPBOARD"))
                    });
                this.lsp.completion.debounce = None;
                this.lsp.completion.request = None;
                this.ext_language.set_incomplete(id, incomplete);
                let first = this.lsp.completion.resolver.start(
                    editor.entity_id(),
                    rope.clone(),
                    encoding,
                    kept,
                );
                (
                    first,
                    this.snippet_variables(&editor, clipboard, cx),
                    provided,
                )
            });
            let Ok((first, variables, provided)) = started else {
                return;
            };
            // Reading a few thousand items, snippets and all, takes several milliseconds, which
            // a frame has not got to spare when the menu is on its way to the screen.
            let listing = Listing {
                rope,
                encoding,
                offset,
                variables,
                server: result.items,
                first,
                resolvable,
                provided,
                snippets,
                order,
                built_in,
            };
            let items = cx
                .background_executor()
                .spawn(async move { listing.items() })
                .await;
            if !(failed && items.is_empty()) {
                editor.update(cx, |view, cx| view.show_completions(items, cx));
            }
        })
        .detach();
    }

    /// The web language of `editor`'s document when it has tables of its own: CSS, SCSS, Sass,
    /// Less and HTML. They are not given the words of the file as well, which would only crowd
    /// them, and the `trigger` is what was typed.
    fn built_in_dialect(
        editor: &Entity<EditorView>,
        trigger: Option<char>,
        cx: &Context<Self>,
    ) -> Option<(Dialect, Option<char>)> {
        let language = editor.read(cx).language()?;
        Dialect::of_language(language.name()).map(|dialect| (dialect, trigger))
    }

    /// What completes the word at `offset` when nothing answers for the document: the words the
    /// language reserves and the words of the text. Prose is not completed unasked: only the code
    /// and the data of a language that is known.
    fn fallback_words(
        editor: &Entity<EditorView>,
        rope: &Rope,
        offset: usize,
        trigger: Option<char>,
        cx: &Context<Self>,
    ) -> Vec<(String, Completion)> {
        let language = editor
            .read(cx)
            .language()
            .map(|language| language.name().to_owned());
        match language {
            Some(name) if trigger.is_none() && !name.starts_with("Markdown") => {
                fallback::complete(rope, offset, vireo_language::keywords(&name))
            }
            _ => Vec::new(),
        }
    }

    /// Who is asked for the completions at `offset` of `rope`: the snippets, which are at hand
    /// and only for words, the providers of extensions that take the `trigger` and the language
    /// server when it does.
    fn completion_sources(
        &self,
        editor: &Entity<EditorView>,
        (rope, offset): (&Rope, usize),
        trigger: Option<char>,
        cx: &mut Context<Self>,
    ) -> Sources {
        let snippets = if trigger.is_none() {
            let replace = word_start(rope, offset)..offset;
            let mut snippets = self.snippet_completions(editor, &replace, cx);
            snippets.extend(self.extension_snippet_completions(editor, &replace, cx));
            snippets
        } else {
            Vec::new()
        };
        let providers: Vec<ProviderInfo> = providers_for(ProviderKind::Completion, editor, cx)
            .into_iter()
            .filter(|provider| provider_wants(provider, trigger))
            .collect();
        let query = Query::Completion {
            position: position_at(rope, offset),
            trigger,
        };
        let round = Round::ask_providers(providers, editor, (query, None), cx);
        let server = self
            .document_server(editor)
            .filter(|(_, server)| trigger.is_none_or(|trigger| is_trigger(server, trigger)));
        (snippets, round, server)
    }

    /// The selected item of `editor`'s completion list is wanted resolved:
    /// after a short rest of the selection, or at once when it was accepted.
    /// Asking about another item stops the wait for the last one.
    pub(super) fn lsp_resolve_completion(
        &mut self,
        editor: &Entity<EditorView>,
        key: u64,
        immediate: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if immediate {
            self.lsp.completion.debounce = None;
            self.resolve_completion_now(editor, key, window, cx);
            return;
        }
        let editor = editor.clone();
        self.lsp.completion.debounce = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(RESOLVE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.lsp.completion.debounce = None;
                this.resolve_completion_now(&editor, key, window, cx);
            });
        }));
    }

    fn resolve_completion_now(
        &mut self,
        editor: &Entity<EditorView>,
        key: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = editor.entity_id();
        match self.lsp.completion.resolver.begin(id, key) {
            Step::Known(resolved) => editor.update(cx, |view, cx| {
                view.resolve_completion(key, Some(resolved), window, cx);
            }),
            Step::Ask(item) => {
                let Some((_, server)) = self.document_server(editor) else {
                    self.lsp.completion.resolver.finish(id, key, None);
                    editor.update(cx, |view, cx| {
                        view.resolve_completion(key, None, window, cx);
                    });
                    return;
                };
                let request = server.resolve_completion(&item);
                let editor = editor.clone();
                // Replacing the task drops the question about the last item.
                self.lsp.completion.request = Some(cx.spawn_in(window, async move |this, cx| {
                    let answer = request.await.ok();
                    let _ = this.update_in(cx, |this, window, cx| {
                        let resolver = &mut this.lsp.completion.resolver;
                        if let Some(resolved) = resolver.finish(editor.entity_id(), key, answer) {
                            editor.update(cx, |view, cx| {
                                view.resolve_completion(key, Some(resolved), window, cx);
                            });
                        }
                    });
                }));
            }
            Step::Waiting | Step::Stale => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use vireo_lsp::lsp_types::{InsertTextFormat, Position, Range, TextEdit};

    use crate::settings::SnippetSuggestions;

    use super::*;

    fn snippet(text: &str) -> CompletionItem {
        CompletionItem {
            label: "snip".to_owned(),
            insert_text: Some(text.to_owned()),
            insert_text_format: Some(InsertTextFormat::SNIPPET),
            kind: Some(CompletionItemKind::SNIPPET),
            ..CompletionItem::default()
        }
    }

    fn complete(item: CompletionItem, variables: &Variables) -> Completion {
        let rope = Rope::from_str("let x = sn");
        Request {
            rope: &rope,
            encoding: PositionEncoding::Utf16,
            offset: 10,
            word_start: 8,
            variables,
        }
        .completion(item, None)
        .1
    }

    #[test]
    fn a_snippet_item_keeps_its_stops_mirrors_and_choices() {
        let item = complete(
            snippet("fn ${1:name}(${2|a,b|}) { $1 $0 }"),
            &Variables::default(),
        );
        assert_eq!(item.kind, CompletionKind::Snippet);
        assert_eq!(item.insert_text, "fn name(a) { name  }");
        assert_eq!(item.stops.len(), 3);
        assert_eq!(item.stops[0].ranges, [3..7, 13..17]);
        assert_eq!(item.stops[1].choices, ["a", "b"]);
        assert_eq!(item.replace, 8..10);
    }

    #[test]
    fn variables_take_their_values_from_where_the_snippet_goes() {
        let variables = Variables {
            file: Some("/work/src/lib.rs".into()),
            selected_text: "picked".to_owned(),
            ..Variables::default()
        };
        let item = complete(snippet("// $TM_FILENAME: $TM_SELECTED_TEXT$0"), &variables);
        assert_eq!(item.insert_text, "// lib.rs: picked");
    }

    fn offered(label: &str) -> vireo_extensions::CompletionItem {
        vireo_extensions::CompletionItem {
            label: label.to_owned(),
            kind: ItemKind::Keyword,
            detail: None,
            docs: None,
            insert: None,
            snippet: false,
            replace: None,
            edits: Vec::new(),
            sort: None,
            filter: None,
            preselect: false,
        }
    }

    fn provide(item: vireo_extensions::CompletionItem) -> (String, Completion) {
        let rope = Rope::from_str("let x = sn\n");
        let variables = Variables::default();
        Request {
            rope: &rope,
            encoding: PositionEncoding::Utf16,
            offset: 10,
            word_start: 8,
            variables: &variables,
        }
        .provided(item)
    }

    /// What the menu lists for `source`, which has `|` where the cursor is, in a language the
    /// built-in tables serve, after a server that named `named`.
    fn listed(dialect: Dialect, source: &str, named: &[&str]) -> Vec<Completion> {
        let offset = source.find('|').unwrap();
        Listing {
            rope: Rope::from_str(&source.replacen('|', "", 1)),
            encoding: PositionEncoding::Utf16,
            offset,
            variables: Variables::default(),
            server: named
                .iter()
                .map(|label| CompletionItem {
                    label: (*label).to_owned(),
                    ..CompletionItem::default()
                })
                .collect(),
            first: 0,
            resolvable: false,
            provided: Vec::new(),
            snippets: Vec::new(),
            order: SnippetSuggestions::default(),
            built_in: Some((dialect, None)),
        }
        .items()
    }

    #[test]
    fn the_built_in_tables_complete_a_stylesheet_without_a_server() {
        let items = listed(Dialect::Css, "a { disp| }", &[]);
        let display = items.iter().find(|item| item.label == "display").unwrap();
        assert_eq!(display.kind, CompletionKind::Property);
        // A property is written with its colon, and the cursor goes where the value does.
        assert_eq!(display.insert_text, "display: ;");
        assert_eq!(display.stops[0].ranges[0], 9..9);
        assert_eq!(display.replace, 4..8);
    }

    #[test]
    fn a_property_is_listed_with_what_it_does_and_the_names_of_colors_as_colors() {
        let items = listed(Dialect::Css, "a { disp| }", &[]);
        let display = items.iter().find(|item| item.label == "display").unwrap();
        let docs = display.documentation.as_ref().unwrap().text();
        assert!(
            docs.starts_with("How the box takes part in layout"),
            "{docs}"
        );
        let items = listed(Dialect::Css, "a { color: re| }", &[]);
        let red = items.iter().find(|item| item.label == "red").unwrap();
        assert_eq!(red.kind, CompletionKind::Color);
        assert!(red.documentation.is_none());
    }

    #[test]
    fn what_a_server_names_is_not_listed_twice() {
        let items = listed(Dialect::Css, "a { co| }", &["color"]);
        assert_eq!(items.iter().filter(|item| item.label == "color").count(), 1);
        // The one that is left is the server's.
        let color = items.iter().find(|item| item.label == "color").unwrap();
        assert_eq!(color.insert_text, "color");
        assert!(items.iter().any(|item| item.label == "column-count"));
    }

    #[test]
    fn markup_is_completed_too() {
        let items = listed(Dialect::Html, "<p><di|", &[]);
        assert!(items.iter().any(|item| item.label == "div"));
        let items = listed(Dialect::Html, "<div><span></|", &[]);
        assert_eq!(items[0].label, "</span>");
    }

    #[test]
    fn an_item_of_a_provider_replaces_the_word_and_sorts_by_its_label() {
        let (sort, item) = provide(offered("snake"));
        assert_eq!(sort, "snake");
        assert_eq!(item.insert_text, "snake");
        assert_eq!(item.filter_text, "snake");
        assert_eq!(item.replace, 8..10);
        assert_eq!(item.kind, CompletionKind::Keyword);
        assert_eq!(item.resolve, None);
    }

    #[test]
    fn a_provider_may_name_the_range_the_snippet_and_the_edits() {
        let mut item = offered("fn");
        item.insert = Some("fn ${1:name}() {}".to_owned());
        item.snippet = true;
        item.sort = Some("0".to_owned());
        item.replace = Some(vireo_extensions::Span {
            from: vireo_extensions::Position::new(0, 4),
            to: vireo_extensions::Position::new(0, 5),
        });
        item.edits = vec![vireo_extensions::TextEdit {
            start: vireo_extensions::Position::new(0, 0),
            end: vireo_extensions::Position::new(0, 0),
            text: "use x;\n".to_owned(),
        }];
        let (sort, item) = provide(item);
        assert_eq!(sort, "0");
        assert_eq!(item.insert_text, "fn name() {}");
        assert_eq!(item.stops.len(), 2);
        assert_eq!(item.replace, 4..5);
        assert_eq!(item.additional_edits[0].range, 0..0);
        assert_eq!(item.additional_edits[0].text, "use x;\n");
    }

    #[test]
    fn a_provider_is_asked_for_the_triggers_it_named_and_for_typing() {
        let provider = ProviderInfo {
            extension: "a.b".to_owned(),
            id: 1,
            kind: ProviderKind::Completion,
            triggers: vec!['@'],
            deadline: Duration::from_millis(150),
            typing: false,
            delay: Duration::ZERO,
        };
        assert!(provider_wants(&provider, None));
        assert!(provider_wants(&provider, Some('@')));
        assert!(!provider_wants(&provider, Some('.')));
    }

    #[test]
    fn plain_items_are_not_read_as_snippets() {
        let plain = CompletionItem {
            label: "cost".to_owned(),
            insert_text: Some("$1 ${2:x}".to_owned()),
            ..CompletionItem::default()
        };
        let item = complete(plain, &Variables::default());
        assert_eq!(item.insert_text, "$1 ${2:x}");
        assert_eq!(item.stops, []);
    }

    #[test]
    fn the_text_edit_of_an_item_sets_what_it_replaces() {
        let mut edited = snippet("x$0");
        edited.text_edit = Some(CompletionTextEdit::Edit(TextEdit {
            range: Range::new(Position::new(0, 4), Position::new(0, 9)),
            new_text: "y$0".to_owned(),
        }));
        let item = complete(edited, &Variables::default());
        assert_eq!((item.insert_text.as_str(), item.replace), ("y", 4..9));
    }

    #[test]
    fn the_clipboard_is_read_only_for_snippets_that_use_it() {
        assert!(mentions_clipboard(&[snippet("a ${CLIPBOARD:b}")]));
        assert!(mentions_clipboard(&[snippet("a"), snippet("$CLIPBOARD")]));
        assert!(!mentions_clipboard(&[snippet("$TM_FILENAME")]));
        // Plain text that happens to say so is not a snippet.
        let plain = CompletionItem {
            insert_text: Some("CLIPBOARD".to_owned()),
            ..CompletionItem::default()
        };
        assert!(!mentions_clipboard(&[plain]));
    }

    #[test]
    fn five_thousand_items_of_a_server_are_made_in_a_fraction_of_a_frame() {
        let rope = Rope::from_str("let x = sn");
        let variables = Variables::default();
        let request = Request {
            rope: &rope,
            encoding: PositionEncoding::Utf16,
            offset: 10,
            word_start: 8,
            variables: &variables,
        };
        let items: Vec<CompletionItem> = (0..5_000)
            .map(|number| CompletionItem {
                label: format!("method_{number}"),
                detail: Some("(&self) -> Option<usize>".to_owned()),
                insert_text: Some(format!("method_{number}(${{1:value}})$0")),
                insert_text_format: Some(InsertTextFormat::SNIPPET),
                kind: Some(CompletionItemKind::METHOD),
                ..CompletionItem::default()
            })
            .collect();

        let started = std::time::Instant::now();
        let made: Vec<_> = items
            .into_iter()
            .map(|item| request.completion(item, None))
            .collect();
        let made = arrange(made, Vec::new(), SnippetSuggestions::Last);
        eprintln!("{:?} to make {} items", started.elapsed(), made.len());

        assert_eq!(made.len(), 5_000);
        // A debug build is far slower than the one that is used.
        assert!(started.elapsed() < Duration::from_millis(1500));
    }
}
