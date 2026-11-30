//! Snippets in the workspace: the files the user keeps them in, read and
//! kept up to date, the completions they make, the commands that edit and
//! insert them, and the values their variables take where they go.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use ropey::Rope;
use vireo_editor_core::{Expansion, Snippet, Variables};
use vireo_editor_view::{Completion, CompletionKind, EditorView, languages};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Task, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::actions::{ConfigureSnippets, InsertSnippet};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::settings::SnippetSuggestions;
use crate::snippets::{
    Library, Stamp, UserSnippet, file_stem, is_snippet_file, language_ids, snippets_dir, template,
};

/// How often the snippet files are looked at for changes made elsewhere.
const POLL: Duration = Duration::from_millis(1500);

/// Mistakes in the files shown at most this many at a time.
const PROBLEMS_SHOWN: usize = 6;

/// A snippet file to open or start.
enum Target {
    /// The one for snippets of any language.
    Global,
    /// The one of a language, by its name.
    Language(String),
    /// The one of text that has no language.
    PlainText,
}

impl Target {
    /// The language, when the file is of one.
    fn language_name(&self) -> Option<&str> {
        match self {
            Self::Language(name) => Some(name),
            Self::Global | Self::PlainText => None,
        }
    }

    /// What the choice is called.
    fn label(&self) -> String {
        match self {
            Self::Global => "New Global Snippets File".to_owned(),
            Self::Language(name) => name.clone(),
            Self::PlainText => "Plain Text".to_owned(),
        }
    }

    /// The name of the file in the snippets folder.
    fn file(&self) -> String {
        let stem = match self {
            Self::Global => "global".to_owned(),
            Self::Language(name) => file_stem(Some(name)),
            Self::PlainText => file_stem(None),
        };
        format!("{stem}.json")
    }

    /// What the file starts with when there is none.
    fn template(&self) -> String {
        template(self.language_name(), matches!(self, Self::Global))
    }
}

/// What a notification says of the mistakes found in the files: the first
/// few, and how many more there are.
fn problem_lines(problems: &[String]) -> String {
    let mut lines: Vec<String> = problems.iter().take(PROBLEMS_SHOWN).cloned().collect();
    if problems.len() > PROBLEMS_SHOWN {
        lines.push(format!("…and {} more.", problems.len() - PROBLEMS_SHOWN));
    }
    lines.push("The other snippets were loaded.".to_owned());
    lines.join(
        "
",
    )
}

/// What the workspace keeps of the user's snippets.
#[derive(Default)]
pub(super) struct SnippetState {
    library: Arc<Library>,
    /// What the files looked like when they were read.
    stamp: Stamp,
    /// The look at the files for changes, for as long as the workspace is.
    poll: Option<Task<()>>,
}

/// The word that ends or surrounds `offset`: letters, digits and underscores.
pub(super) fn word_around(rope: &Rope, offset: usize) -> String {
    let at = rope.byte_to_char(offset.min(rope.len_bytes()));
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let before: Vec<char> = rope.chars_at(at).reversed().take_while(word).collect();
    let after = rope.chars_at(at).take_while(word);
    before.into_iter().rev().chain(after).collect()
}

/// Where the word before `offset` starts.
pub(super) fn word_start(rope: &Rope, offset: usize) -> usize {
    let mut start = offset;
    let mut chars = rope.chars_at(rope.byte_to_char(offset)).reversed();
    while let Some(c) = chars.next()
        && (c.is_alphanumeric() || c == '_')
    {
        start -= c.len_utf8();
    }
    start
}

/// The item for one prefix of `snippet`, written with `expansion`, that
/// replaces `replace` when accepted.
fn completion(
    (name, description): (&str, &str),
    prefix: &str,
    expansion: &Expansion,
    replace: Range<usize>,
) -> Completion {
    let detail = if description.is_empty() {
        name
    } else {
        description
    };
    Completion {
        label: prefix.to_owned(),
        detail: Some(detail.to_owned()),
        documentation: None,
        kind: CompletionKind::Snippet,
        filter_text: prefix.to_owned(),
        insert_text: expansion.text.clone(),
        replace,
        stops: expansion.stops.clone(),
        additional_edits: Vec::new(),
        resolve: None,
        preselect: false,
    }
}

/// The items of the list as one: those of the language server and the
/// snippets, each with the text it is sorted by, arranged as `order` says.
/// The sorting is stable, so an item of the server comes before a snippet
/// that sorts the same.
pub(super) fn arrange(
    mut server: Vec<(String, Completion)>,
    mut snippets: Vec<(String, Completion)>,
    order: SnippetSuggestions,
) -> Vec<Completion> {
    server.sort_by(|a, b| a.0.cmp(&b.0));
    snippets.sort_by(|a, b| a.0.cmp(&b.0));
    let all: Vec<(String, Completion)> = match order {
        SnippetSuggestions::First => snippets.into_iter().chain(server).collect(),
        SnippetSuggestions::Last => server.into_iter().chain(snippets).collect(),
        SnippetSuggestions::Inline => {
            let mut all: Vec<_> = server.into_iter().chain(snippets).collect();
            all.sort_by(|a, b| a.0.cmp(&b.0));
            all
        }
    };
    all.into_iter().map(|(_, item)| item).collect()
}

impl Workspace {
    /// What the variables of a snippet inserted at the newest cursor of
    /// `editor` stand for. The clipboard is only read when `clipboard` asks
    /// for it, as few snippets use it.
    pub(super) fn snippet_variables(
        &self,
        editor: &Entity<EditorView>,
        clipboard: bool,
        cx: &mut Context<Self>,
    ) -> Variables {
        let clipboard = clipboard
            .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
            .flatten();
        let view = editor.read(cx);
        let buffer = view.editor().buffer();
        let rope = buffer.rope();
        let selection = view.editor().selections().newest();
        let row = buffer.offset_to_point(selection.head).row;
        let language = view.language();
        Variables {
            file: view.path().map(ToOwned::to_owned),
            workspace: view
                .path()
                .and_then(|path| self.root_for(path))
                .or_else(|| self.project_root())
                .map(ToOwned::to_owned),
            selected_text: buffer.slice(selection.range()).to_string(),
            current_line: buffer
                .line(row)
                .to_string()
                .trim_end_matches(['\r', '\n'])
                .to_owned(),
            current_word: word_around(rope, selection.head),
            line_index: row,
            cursor_index: 0,
            clipboard,
            line_comment: language
                .and_then(|language| language.line_comment())
                .map(|prefix| prefix.trim_end().to_owned()),
            block_comment: language
                .and_then(|language| language.block_comment())
                .map(|(start, end)| (start.to_owned(), end.to_owned())),
            clock: None,
        }
    }

    /// The snippets of the user for the language of `editor`.
    fn snippets_for(&self, editor: &Entity<EditorView>, cx: &Context<Self>) -> Vec<UserSnippet> {
        let view = editor.read(cx);
        let ids = language_ids(view.language().map(|language| language.name()));
        self.snippets
            .library
            .for_language(&ids)
            .into_iter()
            .cloned()
            .collect()
    }

    /// The items the user's snippets add to the completions of `editor`, for
    /// the word that is `replace`, each with the text it is sorted by.
    pub(super) fn snippet_completions(
        &self,
        editor: &Entity<EditorView>,
        replace: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Completion)> {
        let snippets: Vec<UserSnippet> = self
            .snippets_for(editor, cx)
            .into_iter()
            .filter(|snippet| !snippet.prefixes.is_empty())
            .collect();
        if snippets.is_empty() {
            return Vec::new();
        }
        let clipboard = snippets.iter().any(UserSnippet::uses_clipboard);
        let variables = self.snippet_variables(editor, clipboard, cx);
        let mut items = Vec::new();
        for snippet in &snippets {
            let expansion = Snippet::parse(&snippet.body).expand_with(&variables);
            for prefix in &snippet.prefixes {
                let item = completion(
                    (&snippet.name, &snippet.description),
                    prefix,
                    &expansion,
                    replace.clone(),
                );
                items.push((prefix.clone(), item));
            }
        }
        items
    }

    /// The items the snippets of extensions add to the completions of `editor`, for the word
    /// that is `replace`, each with the text it is sorted by.
    pub(super) fn extension_snippet_completions(
        &self,
        editor: &Entity<EditorView>,
        replace: &Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Completion)> {
        let language = editor
            .read(cx)
            .language()
            .map(|language| language.name().to_owned());
        let snippets = crate::extensions::extension_snippets(language.as_deref(), cx);
        if snippets.is_empty() {
            return Vec::new();
        }
        let clipboard = snippets
            .iter()
            .any(|(_, snippet)| snippet.body.contains("CLIPBOARD"));
        let variables = self.snippet_variables(editor, clipboard, cx);
        let mut items = Vec::new();
        for (_, snippet) in &snippets {
            let expansion = Snippet::parse(&snippet.body).expand_with(&variables);
            for prefix in &snippet.prefixes {
                let item = completion(
                    (&snippet.name, &snippet.description),
                    prefix,
                    &expansion,
                    replace.clone(),
                );
                items.push((prefix.clone(), item));
            }
        }
        items
    }

    // ---- the files ----

    /// Reads the snippet files now and keeps looking at them, so that what
    /// is written to them, here or elsewhere, is what is offered.
    pub(super) fn watch_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = snippets_dir() else {
            return;
        };
        self.snippets.poll = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                let stamp = {
                    let dir = dir.clone();
                    cx.background_executor()
                        .spawn(async move { Stamp::of(&dir) })
                        .await
                };
                let Ok(changed) = this.update(cx, |this, _| this.snippets.stamp != stamp) else {
                    break;
                };
                if changed {
                    let library = {
                        let dir = dir.clone();
                        cx.background_executor()
                            .spawn(async move { Library::load(&dir) })
                            .await
                    };
                    let applied = this.update_in(cx, |this, window, cx| {
                        this.snippets_loaded(stamp, library, window, cx);
                    });
                    if applied.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(POLL).await;
            }
        }));
    }

    /// Takes in the files as they were read, and says what is wrong in them.
    fn snippets_loaded(
        &mut self,
        stamp: Stamp,
        library: Library,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let problems = library.problems.clone();
        self.snippets.stamp = stamp;
        self.snippets.library = Arc::new(library);
        if !problems.is_empty() {
            let text = problem_lines(&problems);
            // The window may have no root to show notifications in yet.
            window.defer(cx, move |window, cx| {
                window.push_notification(
                    Toast::error(text).title("The snippet files have mistakes"),
                    cx,
                );
            });
        }
    }

    /// Reads the files again once one was saved from an editor, which says
    /// that it was.
    pub(super) fn snippets_saved(
        &mut self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if snippets_dir().is_none_or(|dir| !is_snippet_file(path, &dir)) {
            return;
        }
        if self.reload_snippets(window, cx) {
            window.push_notification(Toast::success("Snippets applied."), cx);
        }
    }

    /// Reads the snippet files again and takes them in; whether they were
    /// all in order.
    pub(super) fn reload_snippets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(dir) = snippets_dir() else {
            return true;
        };
        let (stamp, library) = (Stamp::of(&dir), Library::load(&dir));
        let fine = library.problems.is_empty();
        self.snippets_loaded(stamp, library, window, cx);
        fine
    }

    // ---- the commands ----

    /// Lists the languages to choose the snippets file of, and opens it,
    /// creating it from an example first when there is none.
    pub(super) fn configure_snippets(
        &mut self,
        _: &ConfigureSnippets,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = snippets_dir() else {
            window.push_notification(
                Toast::error("There is no configuration folder to keep snippets in."),
                cx,
            );
            return;
        };
        let current = self
            .active_editor()
            .and_then(|editor| editor.read(cx).language().map(|l| l.name().to_owned()));
        let mut names: Vec<String> = languages(cx).names().map(str::to_owned).collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.retain(|name| Some(name) != current.as_ref());
        // A file for any language, the language being edited, then the rest.
        let targets: Vec<Target> = std::iter::once(Target::Global)
            .chain(current.iter().cloned().map(Target::Language))
            .chain(names.into_iter().map(Target::Language))
            .chain(std::iter::once(Target::PlainText))
            .collect();
        let items = targets
            .iter()
            .map(|target| {
                let exists = dir.join(target.file()).exists();
                let mut detail = target.file();
                if target.language_name().is_some() && target.language_name() == current.as_deref()
                {
                    detail.push_str(" · current language");
                }
                if exists {
                    detail.push_str(" · exists");
                }
                QuickItem {
                    icon: Some(IconName::TextCursorInput),
                    label: target.label().into(),
                    detail: detail.into(),
                    ..QuickItem::default()
                }
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select a language, or a new global file, to write snippets for".into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(target) = item.and_then(|index| targets.get(index)) else {
                return;
            };
            this.open_config_file(dir.join(target.file()), &target.template(), window, cx);
        });
    }

    /// Lists the snippets for the language of the active editor and inserts
    /// the one chosen at the cursor.
    pub(super) fn insert_snippet(
        &mut self,
        _: &InsertSnippet,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let found = self.snippets_for(&editor, cx);
        if found.is_empty() {
            window.push_notification(
                Toast::info(
                    "No snippets for this language yet. Snippets: Configure User Snippets starts a file for them.",
                ),
                cx,
            );
            return;
        }
        let items = found
            .iter()
            .map(|snippet| {
                let mut detail = snippet.prefixes.join(", ");
                if !snippet.description.is_empty() {
                    if !detail.is_empty() {
                        detail.push_str(" · ");
                    }
                    detail.push_str(&snippet.description);
                }
                QuickItem {
                    icon: Some(IconName::TextCursorInput),
                    label: snippet.name.clone().into(),
                    detail: detail.into(),
                    ..QuickItem::default()
                }
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select a snippet to insert".into(),
            items,
            empty_text: Some("No matching snippets".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some(snippet) = item.and_then(|index| found.get(index)) else {
                return;
            };
            this.focus_active(window, cx);
            let variables = this.snippet_variables(&editor, snippet.uses_clipboard(), cx);
            let expansion = Snippet::parse(&snippet.body).expand_with(&variables);
            editor.update(cx, |view, cx| view.insert_snippet(expansion, window, cx));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str) -> Completion {
        Completion {
            label: label.to_owned(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Other,
            filter_text: label.to_owned(),
            insert_text: label.to_owned(),
            replace: 0..0,
            stops: Vec::new(),
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        }
    }

    fn keyed(labels: &[&str]) -> Vec<(String, Completion)> {
        labels
            .iter()
            .map(|label| ((*label).to_owned(), item(label)))
            .collect()
    }

    fn labels(items: &[Completion]) -> Vec<&str> {
        items.iter().map(|item| item.label.as_str()).collect()
    }

    #[test]
    fn snippets_go_before_after_or_among_the_other_completions() {
        let server = || keyed(&["b", "d", "a"]);
        let snippets = || keyed(&["c", "aa"]);
        assert_eq!(
            labels(&arrange(server(), snippets(), SnippetSuggestions::First)),
            ["aa", "c", "a", "b", "d"]
        );
        assert_eq!(
            labels(&arrange(server(), snippets(), SnippetSuggestions::Last)),
            ["a", "b", "d", "aa", "c"]
        );
        assert_eq!(
            labels(&arrange(server(), snippets(), SnippetSuggestions::Inline)),
            ["a", "aa", "b", "c", "d"]
        );
    }

    #[test]
    fn what_sorts_the_same_keeps_the_server_first() {
        let mut snippet = item("snippet");
        snippet.kind = CompletionKind::Snippet;
        let snippets = vec![("log".to_owned(), snippet)];
        let server = vec![("log".to_owned(), item("server"))];
        let arranged = arrange(server, snippets, SnippetSuggestions::Inline);
        assert_eq!(labels(&arranged), ["server", "snippet"]);
        // Either list alone is just sorted.
        assert_eq!(
            labels(&arrange(
                Vec::new(),
                keyed(&["b", "a"]),
                SnippetSuggestions::Last
            )),
            ["a", "b"]
        );
        assert_eq!(
            labels(&arrange(Vec::new(), Vec::new(), SnippetSuggestions::First)),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn a_snippet_is_listed_by_its_prefix_with_what_it_is_for() {
        let snippet = UserSnippet {
            name: "Print a value".to_owned(),
            prefixes: vec!["log".to_owned(), "pr".to_owned()],
            body: "println!(\"${1:x}\");$0".to_owned(),
            description: "Print".to_owned(),
            scope: Vec::new(),
        };
        let expansion = Snippet::parse(&snippet.body).expand_with(&Variables::default());
        let listed = completion(
            (&snippet.name, &snippet.description),
            "pr",
            &expansion,
            4..6,
        );
        assert_eq!(listed.label, "pr");
        assert_eq!(listed.filter_text, "pr");
        assert_eq!(listed.detail.as_deref(), Some("Print"));
        assert_eq!(listed.kind, CompletionKind::Snippet);
        assert_eq!(listed.insert_text, "println!(\"x\");");
        assert_eq!(listed.replace, 4..6);
        assert_eq!(listed.stops.len(), 2);
        // Without a description the name tells.
        let plain = UserSnippet {
            description: String::new(),
            ..snippet
        };
        let listed = completion((&plain.name, &plain.description), "log", &expansion, 0..0);
        assert_eq!(listed.detail.as_deref(), Some("Print a value"));
    }

    #[test]
    fn each_choice_of_the_picker_is_a_file_in_the_snippets_folder() {
        let files = [
            (Target::Global, "global.json", "New Global Snippets File"),
            (Target::Language("Rust".to_owned()), "rust.json", "Rust"),
            (Target::Language("C++".to_owned()), "cpp.json", "C++"),
            (Target::PlainText, "plaintext.json", "Plain Text"),
        ];
        for (target, file, label) in files {
            assert_eq!(target.file(), file);
            assert_eq!(target.label(), label);
        }
        // A new file is made for what it is for.
        assert!(Target::Global.template().contains("any language"));
        assert!(
            Target::Language("Rust".to_owned())
                .template()
                .contains("for Rust")
        );
        assert_eq!(Target::Global.language_name(), None);
        assert_eq!(
            Target::Language("Go".to_owned()).language_name(),
            Some("Go")
        );
    }

    #[test]
    fn a_few_mistakes_are_listed_and_the_rest_counted() {
        let one = vec!["rust.json: bad".to_owned()];
        assert_eq!(
            problem_lines(&one),
            "rust.json: bad
The other snippets were loaded."
        );
        let many: Vec<String> = (1..=9).map(|n| format!("p{n}")).collect();
        let text = problem_lines(&many);
        assert!(
            text.starts_with(
                "p1
p2
p3
p4
p5
p6
"
            ),
            "{text}"
        );
        assert!(text.contains("…and 3 more."), "{text}");
        assert!(!text.contains("p7"), "{text}");
    }

    #[test]
    fn the_word_at_the_cursor_is_found_on_either_side() {
        let rope = Rope::from_str("let foo_bar = 1;");
        assert_eq!(word_around(&rope, 4), "foo_bar");
        assert_eq!(word_around(&rope, 7), "foo_bar");
        assert_eq!(word_around(&rope, 11), "foo_bar");
        // Between a word and a space the word still counts; between spaces
        // there is none.
        assert_eq!(word_around(&rope, 3), "let");
        assert_eq!(word_around(&Rope::from_str("a  b"), 2), "");
        assert_eq!(word_around(&rope, 999), "");
        assert_eq!(word_around(&Rope::from_str("é_x"), 3), "é_x");
    }

    #[test]
    fn the_word_before_the_cursor_starts_where_the_letters_do() {
        let rope = Rope::from_str("let foo_bar = 1;");
        assert_eq!(word_start(&rope, 7), 4);
        assert_eq!(word_start(&rope, 4), 4);
        assert_eq!(word_start(&rope, 12), 12);
        assert_eq!(word_start(&Rope::from_str("é_x"), 4), 0);
    }
}
