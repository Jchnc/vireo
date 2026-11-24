//! Showing and hiding the values of `.env` files: the command, and the
//! button at the end of the bar above the editor that runs it.

use vireo_editor_view::EditorView;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::{AnyElement, Context, Entity, IntoElement as _, Window};

use super::Workspace;
use crate::actions::ToggleEnvValues;
use crate::breadcrumbs::trailing_button;
use crate::keybindings::with_shortcut;
use crate::settings;

/// Width of the button, which the breadcrumbs that share its row leave free.
pub(super) const WIDTH: f32 = 100.0;

impl Workspace {
    /// Hides the values of `.env` files, or shows them, in every editor, and
    /// keeps the choice in the settings file.
    pub(super) fn toggle_env_values(
        &mut self,
        _: &ToggleEnvValues,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut settings = settings::settings(cx);
        settings.files.env_censor = !settings.files.env_censor;
        let hide = settings.files.env_censor;
        cx.set_global(settings);
        self.apply_view_settings(window, cx);
        Self::save_flag("files.env_censor", hide, window, cx);
    }
}

/// The button that shows or hides the values of the `.env` file in
/// `editor`, or `None` for any other file. It sits at the end of the bar
/// above the text, like the button of the Markdown preview, and is tinted
/// in the warning color while the values show.
pub(super) fn pill(editor: &Entity<EditorView>, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !editor.read(cx).holds_secrets() {
        return None;
    }
    let hidden = settings::settings(cx).files.env_censor;
    let (icon, label, tip) = if hidden {
        (Lucide::Eye, "Show values", "Show Values")
    } else {
        (Lucide::EyeOff, "Hide values", "Hide Values")
    };
    Some(
        trailing_button(
            "env-values",
            label,
            icon,
            (!hidden).then_some(cx.theme().warning),
        )
        .tooltip(with_shortcut(tip, &ToggleEnvValues, cx))
        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleEnvValues), cx))
        .into_any_element(),
    )
}
