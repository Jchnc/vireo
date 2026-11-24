//! Snippets in the workspace: the values their variables take where they go.

use ropey::Rope;
use vireo_editor_core::Variables;
use vireo_editor_view::EditorView;
use vireo_ui::gpui::{Context, Entity};

use super::Workspace;

/// The word that ends or surrounds `offset`: letters, digits and underscores.
fn word_around(rope: &Rope, offset: usize) -> String {
    let at = rope.byte_to_char(offset.min(rope.len_bytes()));
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let before: Vec<char> = rope.chars_at(at).reversed().take_while(word).collect();
    let after = rope.chars_at(at).take_while(word);
    before.into_iter().rev().chain(after).collect()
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
            workspace: self.project.as_ref().map(|project| project.root.clone()),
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
