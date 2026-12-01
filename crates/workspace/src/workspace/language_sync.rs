//! Keeping the open documents on the languages the registry has, when extensions add, change or
//! remove some.

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{Context, Window};
use vireo_ui::toast::Toast;

use super::Workspace;

impl Workspace {
    /// Gives every open document the language the registry now has for it, after the languages
    /// of extensions changed, so that a query that was edited colors and folds the text at once
    /// and a file that has a language at last gets it. Documents that keep their language are not
    /// parsed again.
    pub(super) fn refresh_languages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.items.iter().map(|item| item.editor.clone()).collect();
        let mut changed = false;
        for editor in editors {
            if editor.update(cx, EditorView::refresh_language) {
                // Each language can have settings of its own.
                self.apply_language_settings(&editor, window, cx);
                changed = true;
            }
        }
        if changed {
            self.refresh_outlines(window, cx);
            cx.notify();
        }
    }
}

impl Workspace {
    /// Tells that a language of an extension could not be loaded. It is not an error of the
    /// editor, so the notice is a warning that stays until it is closed, with the place.
    pub(crate) fn show_language_problem(
        title: String,
        message: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.push_notification(Toast::warning(message).title(title), cx);
    }
}
