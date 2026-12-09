//! Wrapping text in an Emmet abbreviation, which asks the user for the abbreviation.

use std::ops::Range;

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Entity, Window};
use vireo_ui::toast::Toast;

use super::Workspace;
use crate::quick_input::QuickInputOptions;

impl Workspace {
    /// Asks for the abbreviation to wrap the text of `range` in, and wraps it.
    pub(super) fn emmet_wrap(
        &mut self,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = QuickInputOptions {
            title: Some("Wrap with Abbreviation".into()),
            placeholder: "Abbreviation, such as ul>li*".into(),
            plain: true,
            ..QuickInputOptions::default()
        };
        let editor = editor.clone();
        self.show_quick_input(options, window, cx, move |_, text, _, _, window, cx| {
            let abbreviation = text.trim().to_owned();
            if abbreviation.is_empty() {
                return;
            }
            let wrapped = editor.update(cx, |view, cx| {
                view.wrap_with_abbreviation(range, &abbreviation, window, cx)
            });
            if let Err(message) = wrapped {
                window.push_notification(Toast::warning(message), cx);
            }
        });
    }
}
