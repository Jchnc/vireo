//! Emmet in the editor: the item at the top of the completion menu that shows what the
//! abbreviation before the cursor expands to, Tab and a command that expand it, and the
//! commands that work on the tags of a markup document.
//!
//! What may be an abbreviation, and where, is the engine's to say (see [`vireo_emmet`]); this
//! file asks it for the text before the cursor and turns the answer into the entry of the menu
//! or into an insertion.

use std::ops::Range;

use vireo_editor_core::{Edit, Editor, expand_snippet};
use vireo_emmet::{Ask, Config, Proposal, Syntax, propose, syntax_of};
use vireo_ui::gpui::{Context, Window};

use super::{Completion, CompletionKind};
use crate::view::{EditorEvent, EditorView};

/// The entry of the menu for `proposal`: the abbreviation, with what it expands to in the
/// panel beside the menu.
fn item_of(proposal: &Proposal) -> Completion {
    let expansion = expand_snippet(&proposal.output.snippet());
    Completion {
        label: proposal.abbreviation.clone(),
        detail: Some("Emmet".to_owned()),
        documentation: None,
        kind: CompletionKind::Emmet,
        filter_text: proposal.abbreviation.clone(),
        insert_text: expansion.text,
        replace: proposal.range.clone(),
        stops: expansion.stops,
        additional_edits: Vec::new(),
        resolve: None,
        preselect: true,
    }
}

impl EditorView {
    /// Sets how Emmet is offered and expanded in this view.
    pub fn set_emmet(&mut self, config: Config) {
        if self.features.emmet != config {
            self.features.emmet = config;
            // What the menu shows may not be offered any more.
            self.refilter();
        }
    }

    /// The abbreviation before the cursor and what it expands to, if it is one to be offered when
    /// asked that way. Only a lone cursor with nothing selected has one.
    pub(crate) fn emmet_proposal(&self, ask: Ask) -> Option<Proposal> {
        if !self.features.emmet.enabled {
            return None;
        }
        let language = self.language()?.name();
        // Look at the cheap things first: most files have no syntax of Emmet.
        syntax_of(&self.features.emmet, language)?;
        let editor = self.editor();
        let selections = editor.selections();
        let head = selections.newest();
        if selections.len() != 1 || !head.range().is_empty() {
            return None;
        }
        let text = editor.buffer().rope().to_string();
        propose(&self.features.emmet, language, &text, head.head, ask)
    }

    /// The Emmet entry for the menu, when what is before the cursor is an abbreviation to offer.
    pub(super) fn emmet_item(&self) -> Option<Completion> {
        self.emmet_proposal(Ask::Menu)
            .map(|proposal| item_of(&proposal))
    }

    /// Opens the menu with the Emmet entry alone, when the text before the cursor is an
    /// abbreviation to offer and no menu is open. What the typing was is the caller's to know:
    /// it is for the characters that start a word or end one, which ask for completions.
    pub(crate) fn offer_emmet(&mut self, cx: &mut Context<Self>) {
        if self.features.menu_open() {
            return;
        }
        let Some(item) = self.emmet_item() else {
            return;
        };
        let start = item.replace.start;
        self.show_menu(Vec::new(), (start, true, false), cx);
    }

    /// Expands the abbreviation before the cursor in place, as Tab or the command asks, and
    /// starts filling in its tab stops. Whether there was one to expand.
    pub(crate) fn expand_emmet(
        &mut self,
        ask: Ask,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(proposal) = self.emmet_proposal(ask) else {
            return false;
        };
        let item = item_of(&proposal);
        self.insert_item(&item, proposal.range, window, cx);
        true
    }

    /// The syntax the document is read in, when it is a markup one.
    fn markup_syntax(&self) -> Option<Syntax> {
        let name = self.language()?.name();
        syntax_of(&self.features.emmet, name).filter(|syntax| syntax.is_markup())
    }

    /// Asks for the abbreviation to wrap what is selected, or the element around the cursor,
    /// in; the window asks the user and answers with [`EditorView::wrap_with_abbreviation`].
    pub(crate) fn request_emmet_wrap(&mut self, cx: &mut Context<Self>) {
        if !self.features.emmet.enabled || self.language().is_none() {
            return;
        }
        let range = self.wrap_range();
        cx.emit(EditorEvent::EmmetWrapRequested { range });
    }

    /// What a wrap puts in the abbreviation: the selection; with none, the element the cursor
    /// is in when the document is markup, or else the line.
    fn wrap_range(&self) -> Range<usize> {
        let editor = self.editor();
        let selection = editor.selections().newest().range();
        if !selection.is_empty() {
            return selection;
        }
        let buffer = editor.buffer();
        let rope = buffer.rope();
        if self.markup_syntax().is_some() {
            let text = rope.to_string();
            if let Some(range) = vireo_emmet::balance_outward(&text, &selection) {
                return range;
            }
        }
        let row = rope.byte_to_line(selection.start);
        let start = rope.line_to_byte(row);
        let end = if row + 1 < rope.len_lines() {
            rope.line_to_byte(row + 1)
        } else {
            rope.len_bytes()
        };
        let line = rope.byte_slice(start..end).to_string();
        let trimmed = line.trim_end_matches(['\n', '\r']);
        let indent = trimmed.len() - trimmed.trim_start().len();
        start + indent..start + trimmed.len()
    }

    /// Wraps the text of `range` in what `abbreviation` expands to, at its `$#` place (or inside
    /// its innermost element), and starts filling in the tab stops. Whether it could.
    pub fn wrap_with_abbreviation(
        &mut self,
        range: Range<usize>,
        abbreviation: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let name = self
            .language()
            .map(|language| language.name().to_owned())
            .ok_or("This file has no language Emmet knows.")?;
        let syntax = syntax_of(&self.features.emmet, &name)
            .ok_or_else(|| format!("Emmet does not know {name}."))?;
        let text = self.editor().buffer().slice(range.clone()).to_string();
        let output = vireo_emmet::wrap(syntax, abbreviation.trim(), &text)
            .map_err(|error| error.to_string())?;
        let expansion = expand_snippet(&output.snippet());
        let item = Completion {
            label: abbreviation.to_owned(),
            detail: None,
            documentation: None,
            kind: CompletionKind::Emmet,
            filter_text: String::new(),
            insert_text: expansion.text,
            replace: range.clone(),
            stops: expansion.stops,
            additional_edits: Vec::new(),
            resolve: None,
            preselect: false,
        };
        self.insert_item(&item, range, window, cx);
        Ok(())
    }

    /// Grows the selection to the tag pair around it, or to what is inside the pair.
    pub(crate) fn balance_tags(
        &mut self,
        outward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.markup_syntax().is_none() {
            return;
        }
        let selection = self.editor().selections().newest().range();
        let text = self.editor().buffer().rope().to_string();
        let found = if outward {
            vireo_emmet::balance_outward(&text, &selection)
        } else {
            vireo_emmet::balance_inward(&text, &selection)
        };
        if let Some(range) = found {
            self.apply(window, cx, |editor: &mut Editor| {
                editor.set_cursor(range.start, false);
                editor.set_cursor(range.end, true);
            });
        }
    }

    /// Moves the cursor to the tag that goes with the one it is in.
    pub(crate) fn go_to_matching_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.markup_syntax().is_none() {
            return;
        }
        let head = self.editor().selections().newest().head;
        let text = self.editor().buffer().rope().to_string();
        if let Some(offset) = vireo_emmet::matching_pair(&text, head) {
            self.apply(window, cx, |editor: &mut Editor| {
                editor.set_cursor(offset, false);
            });
        }
    }

    /// Takes away the tag the cursor is in, keeping what is inside it.
    pub(crate) fn remove_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.markup_syntax().is_none() {
            return;
        }
        let head = self.editor().selections().newest().head;
        let text = self.editor().buffer().rope().to_string();
        let unit = {
            let editor = self.editor();
            let settings = editor.settings();
            if settings.insert_spaces {
                " ".repeat(settings.tab_width)
            } else {
                "\t".to_owned()
            }
        };
        if let Some(replacement) = vireo_emmet::remove_tag(&text, head, &unit) {
            let edit = Edit {
                range: replacement.range,
                text: replacement.text,
            };
            self.apply(window, cx, |editor: &mut Editor| {
                editor.apply_edits(vec![edit]);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(language: &str, text: &str) -> Option<Completion> {
        let config = Config::default();
        propose(&config, language, text, text.len(), Ask::Menu).map(|found| item_of(&found))
    }

    #[test]
    fn an_abbreviation_is_an_entry_that_replaces_it_and_shows_what_it_expands_to() {
        let item = offered("HTML", "<body>\nul>li*2").unwrap();
        assert_eq!(item.kind, CompletionKind::Emmet);
        assert_eq!(item.label, "ul>li*2");
        assert_eq!(item.replace, 7..14);
        assert!(
            item.insert_text.starts_with("<ul>\n"),
            "{:?}",
            item.insert_text
        );
        assert_eq!(item.insert_text.matches("<li>").count(), 2);
        // The cursor is to land in the first item.
        assert!(matches!(item.stops.as_slice(), [_, ..]));
    }

    #[test]
    fn a_stylesheet_abbreviation_expands_to_declarations() {
        let item = offered("CSS", "a {\n  m10").unwrap();
        assert_eq!(item.insert_text, "margin: 10px;");
    }

    #[test]
    fn words_and_other_languages_are_not_offered() {
        assert!(offered("HTML", "<p>hello").is_none());
        assert!(offered("Rust", "fn main() { ul>li").is_none());
    }

    #[test]
    fn a_large_document_does_not_slow_the_typing_down() {
        let mut text = "<div class=\"row\"><p>some text</p></div>
"
        .repeat(30_000);
        text.push_str("ul>li*3");
        let started = std::time::Instant::now();
        let item = offered("HTML", &text).unwrap();
        eprintln!("{:?} for {} bytes", started.elapsed(), text.len());
        assert_eq!(item.label, "ul>li*3");
        // A debug build is far slower than the one that is used.
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
    }
}
