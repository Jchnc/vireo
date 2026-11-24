//! Showing and hiding the values of `.env` files: the command, and the pill
//! at the end of the bar above the editor that runs it.

use vireo_editor_view::EditorView;
use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use vireo_ui::gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, px,
};
use vireo_ui::tip::{Tip, Tipped};

use super::Workspace;
use crate::actions::ToggleEnvValues;
use crate::keybindings::with_shortcut;
use crate::settings;

/// Width of the pill, which the breadcrumbs that share its row leave free.
pub(super) const WIDTH: f32 = 100.0;

/// Height of the pill; it fits the breadcrumbs row with a pixel to spare.
const HEIGHT: f32 = 18.0;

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

/// The pill that shows or hides the values of the `.env` file in `editor`, or
/// `None` for any other file. It sits at the end of the bar above the text,
/// beside the breadcrumbs or alone when they are off.
pub(super) fn pill(editor: &Entity<EditorView>, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !editor.read(cx).holds_secrets() {
        return None;
    }
    let hidden = settings::settings(cx).files.env_censor;
    let theme = cx.theme().clone();
    let vireo = cx.vireo_theme();
    let background = vireo_ui::color(vireo.colors.editor_background);
    let (icon, label, tip) = if hidden {
        (Lucide::Eye, "Show values", "Show Values")
    } else {
        (Lucide::EyeOff, "Hide values", "Hide Values")
    };
    let detail = if hidden {
        "Values in .env files are hidden. Click to show them everywhere; the text itself is never changed."
    } else {
        "Values in .env files are visible. Click to hide them again."
    };
    let (foreground, hover) = (theme.foreground, theme.list_hover);
    // A shown value is the one state worth a mark: the icon turns to warn.
    let icon_color = if hidden {
        theme.muted_foreground
    } else {
        theme.warning
    };
    let pill = h_flex()
        .id("env-values-pill")
        .h(px(HEIGHT))
        .px(px(7.0))
        .gap(px(5.0))
        .rounded_full()
        .border_1()
        .border_color(theme.border)
        .bg(background.opacity(0.92))
        .text_size(px(11.0))
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover).text_color(foreground))
        .child(Icon::new(icon).with_size(px(12.0)).text_color(icon_color))
        .child(label)
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_env_values(&ToggleEnvValues, window, cx);
        }));
    let tip = Tip::from(with_shortcut(tip, &ToggleEnvValues, cx)).detail(detail);
    Some(Tipped::new("env-values", tip, pill).into_any_element())
}
