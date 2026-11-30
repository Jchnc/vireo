//! Formatting with a formatter an extension registered: the document, the lines of a selection or
//! the text just pasted. What comes back is the whole text as it should be, or the edits to
//! make; either way it is applied as one undo step, in the places that change, so that cursors
//! and marks stay where they were.

use std::ops::Range;

use vireo_editor_core::Edit;
use vireo_editor_view::EditorView;
use vireo_extensions::{Provided, ProviderInfo, ProviderKind, Query};
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::ext_language::{Round, offset_at, position_at, providers_for};
use super::format::{FormatNotice, Part};
use super::{Then, Workspace};

/// The provider that formats `part` of the document of `editor`: one that formats a range when
/// only a range is wanted and one is there, else one that formats the whole document.
pub(super) fn formatter_for(
    editor: &Entity<EditorView>,
    ranged: bool,
    cx: &App,
) -> Option<(ProviderInfo, bool)> {
    if ranged && let Some(provider) = providers_for(ProviderKind::FormatRange, editor, cx).pop() {
        return Some((provider, true));
    }
    providers_for(ProviderKind::Format, editor, cx)
        .pop()
        .map(|provider| (provider, false))
}

/// What formatting `part` of a text of `bytes` asks of a provider.
fn query_of(part: &Part, rope: &ropey::Rope, native_range: bool) -> Query {
    match part {
        Part::Lines(range) | Part::Pasted { range, .. } if native_range => Query::Range {
            from: position_at(rope, range.start),
            to: position_at(rope, range.end),
        },
        _ => Query::Document,
    }
}

/// The edits a provider answered, as byte edits of `rope`.
fn byte_edits(edits: &[vireo_extensions::TextEdit], rope: &ropey::Rope) -> Vec<Edit> {
    edits
        .iter()
        .map(|edit| Edit {
            range: offset_at(rope, edit.start)..offset_at(rope, edit.end),
            text: edit.text.clone(),
        })
        .collect()
}

/// The edits that turn `old` into `new`, only those that reach `range` when there is one.
fn edits_of_text(old: &str, new: &str, range: Option<&Range<usize>>) -> Vec<Edit> {
    let mut changes = vireo_format::diff(old, new);
    if let Some(range) = range {
        changes = vireo_format::changes_in(changes, range);
    }
    vireo_format::edits(&changes)
        .map(|edit| Edit {
            range: edit.range.clone(),
            text: edit.text.clone(),
        })
        .collect()
}

impl Workspace {
    /// Formats `part` of the document of `editor` with `provider`. Nothing changes when it does
    /// not answer in time or the text moved on meanwhile; the person is told when they asked.
    pub(super) fn format_with_provider(
        (provider, native_range): (ProviderInfo, bool),
        editor: &Entity<EditorView>,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Option<Then>,
    ) {
        let asked = then.is_none() && !matches!(part, Part::Pasted { .. });
        let (rope, version, indentation) = {
            let view = editor.read(cx);
            let buffer = view.editor().buffer();
            let settings = view.editor().settings();
            (
                buffer.rope().clone(),
                buffer.version(),
                (
                    u32::try_from(settings.tab_width).unwrap_or(4),
                    settings.insert_spaces,
                ),
            )
        };
        if matches!(&part, Part::Pasted { version: pasted, .. } if *pasted != version) {
            return;
        }
        let query = query_of(&part, &rope, native_range);
        let round = Round::ask_providers(vec![provider], editor, (query, Some(indentation)), cx);
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let collected = Round::gather(round, None, cx.background_executor()).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let answers = collected.into_answers(cx);
                let answered = answers
                    .into_iter()
                    .find_map(|answer| match answer.provided {
                        Provided::Text(text) => Some(Ok(text)),
                        Provided::Edits(edits) => Some(Err(edits)),
                        _ => None,
                    });
                let current = editor.read(cx).editor().buffer().version() == version;
                let range = match &part {
                    Part::Whole => None,
                    Part::Lines(range) | Part::Pasted { range, .. } => Some(range.clone()),
                };
                let edits = answered.map(|answer| match answer {
                    Ok(text) => {
                        let ranged = range.as_ref().filter(|_| !native_range);
                        edits_of_text(&rope.to_string(), &text, ranged)
                    }
                    Err(edits) => byte_edits(&edits, &rope),
                });
                if edits.is_none() && asked {
                    let notice = Toast::info("The formatter of an extension did not answer.")
                        .replacing::<FormatNotice>();
                    window.push_notification(notice, cx);
                }
                // Edits for an older text would land in the wrong places.
                if let Some(edits) = edits.filter(|edits| current && !edits.is_empty()) {
                    editor.update(cx, |view, cx| match &part {
                        Part::Pasted { version, .. } => {
                            view.apply_edits_joined(edits, *version, window, cx);
                        }
                        _ => {
                            view.apply_edits(edits, window, cx);
                        }
                    });
                }
                if let Some(then) = then {
                    then(this, window, cx);
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use ropey::Rope;
    use vireo_extensions::{Position, TextEdit};

    use super::*;

    #[test]
    fn a_whole_text_becomes_the_smallest_edits() {
        let edits = edits_of_text("a  =  1\nb = 2\n", "a = 1\nb = 2\n", None);
        assert_eq!(edits.len(), 1);
        let mut text = String::from("a  =  1\nb = 2\n");
        for edit in edits.iter().rev() {
            text.replace_range(edit.range.clone(), &edit.text);
        }
        assert_eq!(text, "a = 1\nb = 2\n");
    }

    #[test]
    fn a_range_takes_only_the_changes_it_reaches() {
        let old = "a  = 1\nc\nb  = 2\n";
        let new = "a = 1\nc\nb = 2\n";
        let last_line = 9..15;
        let edits = edits_of_text(old, new, Some(&last_line));
        assert_eq!(edits.len(), 1);
        assert!(edits[0].range.start >= 9);
    }

    #[test]
    fn edits_of_a_provider_are_placed_in_bytes() {
        let rope = Rope::from_str("é = 1\n");
        let edits = byte_edits(
            &[TextEdit {
                start: Position::new(0, 1),
                end: Position::new(0, 2),
                text: String::new(),
            }],
            &rope,
        );
        assert_eq!(edits[0].range, 2..3);
    }

    #[test]
    fn a_range_is_asked_natively_only_of_a_provider_that_formats_ranges() {
        let rope = Rope::from_str("one\ntwo\n");
        let part = Part::Lines(4..7);
        assert!(matches!(query_of(&part, &rope, true), Query::Range { .. }));
        assert_eq!(query_of(&part, &rope, false), Query::Document);
        assert_eq!(query_of(&Part::Whole, &rope, true), Query::Document);
    }
}
