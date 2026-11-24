//! Commands that depend on the language of the document: growing the selection
//! along its syntax and commenting out blocks.

use std::ops::Range;

use ropey::Rope;
use vireo_editor_core::Case;
use vireo_language::Syntax;
use vireo_ui::gpui::{Context, Div, InteractiveElement as _, Stateful, Window};

use crate::actions::{
    ExpandSelection, JoinLines, ShrinkSelection, SortLinesAscending, SortLinesDescending,
    ToggleBlockComment, ToggleComment, TransformToLowercase, TransformToTitleCase,
    TransformToUppercase, TrimTrailingWhitespace,
};
use crate::view::{EditorView, edit_actions};

/// How to grow a range to the syntax around it: through the tree of `snapshot` when that was
/// parsed from the text of `version` of the buffer. A tree of older text is not used, since its
/// offsets would not be those of the text.
fn grown_by(
    snapshot: Option<&(Syntax, Rope, u64)>,
    version: u64,
) -> impl Fn(&Rope, Range<usize>) -> Option<Range<usize>> + '_ {
    move |rope, range| {
        let (syntax, _, parsed) = snapshot?;
        if *parsed != version {
            return None;
        }
        syntax.grow_range(rope, range)
    }
}

impl EditorView {
    /// The handlers of the commands that rewrite lines and words, and those that grow the
    /// selection and comment out blocks.
    pub(crate) fn command_actions(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let root = edit_actions!(root, cx, {
            JoinLines => |e| e.join_lines(),
            SortLinesAscending => |e| e.sort_lines(false),
            SortLinesDescending => |e| e.sort_lines(true),
            TransformToUppercase => |e| e.transform_case(Case::Upper),
            TransformToLowercase => |e| e.transform_case(Case::Lower),
            TransformToTitleCase => |e| e.transform_case(Case::Title),
            TrimTrailingWhitespace => |e| e.trim_trailing_whitespace(),
        });
        root.on_action(cx.listener(Self::toggle_block_comment))
            .on_action(cx.listener(Self::expand_selection))
            .on_action(cx.listener(Self::shrink_selection))
    }

    /// Grows every selection to the word, then the piece of syntax, around it.
    pub(crate) fn expand_selection(
        &mut self,
        _: &ExpandSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.syntax.snapshot();
        let version = self.editor.buffer().version();
        let mut history = std::mem::take(&mut self.selection_history);
        self.apply(window, cx, |editor| {
            editor.expand_selection(&mut history, grown_by(snapshot.as_ref(), version));
        });
        self.selection_history = history;
    }

    /// Goes back to the selections from before the last growth.
    pub(crate) fn shrink_selection(
        &mut self,
        _: &ShrinkSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut history = std::mem::take(&mut self.selection_history);
        self.apply(window, cx, |editor| {
            editor.shrink_selection(&mut history);
        });
        self.selection_history = history;
    }

    /// Wraps the selection in the block comment of the language, or takes it off.
    pub(crate) fn toggle_block_comment(
        &mut self,
        _: &ToggleBlockComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delimiters = self
            .language()
            .and_then(|language| language.block_comment())
            .map(|(open, close)| (open.to_owned(), close.to_owned()));
        if let Some((open, close)) = delimiters {
            self.apply(window, cx, |editor| {
                editor.toggle_block_comment(&open, &close);
            });
        }
    }

    /// Comments out the lines with the line comment of the language, or the selection with
    /// its block comment when it has no line comment. Plain text has neither.
    pub(crate) fn toggle_comment(
        &mut self,
        _: &ToggleComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let comment = self.language().map(|language| {
            (
                language.line_comment().map(str::to_owned),
                language
                    .block_comment()
                    .map(|(open, close)| (open.to_owned(), close.to_owned())),
            )
        });
        match comment {
            Some((Some(prefix), _)) => {
                self.apply(window, cx, |editor| editor.toggle_line_comment(&prefix));
            }
            Some((None, Some((open, close)))) => {
                self.apply(window, cx, |editor| {
                    editor.toggle_block_comment(&open, &close);
                });
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use vireo_editor_core::{Buffer, Editor, SelectionHistory};
    use vireo_language::LanguageRegistry;

    use super::*;

    fn parse(language: &str, text: &str) -> (Syntax, Rope, u64) {
        let language = LanguageRegistry::new()
            .by_name(language)
            .expect("bundled language");
        let rope = Rope::from_str(text);
        let syntax = Syntax::parse(language, &rope, None, &AtomicBool::new(false)).expect("parses");
        (syntax, rope, 1)
    }

    fn editor_at(text: &str, offset: usize) -> Editor {
        let mut editor = Editor::new(Buffer::new(text));
        editor.set_cursor(offset, false);
        editor
    }

    fn selected(editor: &Editor) -> Vec<String> {
        let text = editor.buffer().rope().to_string();
        editor
            .selections()
            .iter()
            .map(|selection| text[selection.range()].to_owned())
            .collect()
    }

    #[test]
    fn a_cursor_grows_through_the_syntax_and_shrinks_back() {
        let text = "fn f() {\n    run(\"two words\", 3);\n}\n";
        let snapshot = parse("rust", text);
        let mut editor = editor_at(text, text.find("wor").expect("a word") + 1);
        let mut history = SelectionHistory::default();
        let mut steps = Vec::new();
        while editor.expand_selection(&mut history, grown_by(Some(&snapshot), 1)) {
            steps.push(selected(&editor).remove(0));
        }
        assert_eq!(
            &steps[..5],
            [
                "words",
                "two words",
                "\"two words\"",
                "\"two words\", 3",
                "(\"two words\", 3)"
            ]
        );
        assert_eq!(steps.last().map(String::as_str), Some(text));
        while editor.shrink_selection(&mut history) {}
        assert_eq!(selected(&editor), [""]);
        assert_eq!(
            editor.selections().newest().head,
            text.find("wor").unwrap() + 1
        );
    }

    #[test]
    fn every_cursor_grows_along_the_syntax() {
        let text = "f(alpha, beta);";
        let snapshot = parse("rust", text);
        let mut editor = editor_at(text, 4);
        editor.add_cursor(text.find("eta").expect("a word"));
        let mut history = SelectionHistory::default();
        let grow = || grown_by(Some(&snapshot), 1);
        editor.expand_selection(&mut history, grow());
        assert_eq!(selected(&editor), ["alpha", "beta"]);
        editor.expand_selection(&mut history, grow());
        assert_eq!(selected(&editor), ["alpha, beta"]);
    }

    #[test]
    fn a_tree_of_another_version_of_the_text_is_not_used() {
        let text = "f(alpha, beta);";
        let snapshot = parse("rust", text);
        let mut editor = editor_at(text, 4);
        let mut history = SelectionHistory::default();
        // The word still grows, but the syntax around it does not.
        assert!(editor.expand_selection(&mut history, grown_by(Some(&snapshot), 2)));
        assert_eq!(selected(&editor), ["alpha"]);
        assert!(!editor.expand_selection(&mut history, grown_by(Some(&snapshot), 2)));
    }

    #[test]
    fn a_document_without_a_language_grows_by_words_only() {
        let mut editor = editor_at("plain text", 2);
        let mut history = SelectionHistory::default();
        assert!(editor.expand_selection(&mut history, grown_by(None, 1)));
        assert_eq!(selected(&editor), ["plain"]);
        assert!(!editor.expand_selection(&mut history, grown_by(None, 1)));
    }
}
