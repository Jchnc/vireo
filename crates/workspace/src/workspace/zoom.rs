//! Zooming: the whole window with Ctrl+= and Ctrl+-, and the text of the editors alone with the
//! mouse wheel.

use vireo_ui::gpui::{Context, Window};
use vireo_ui::zoom;

use super::Workspace;
use crate::actions::{ResetZoom, ZoomIn, ZoomOut};
use crate::settings;

/// Points the editor text grows or shrinks by with one notch of the mouse wheel.
const FONT_STEP: f32 = 1.0;

impl Workspace {
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn zoom_in(&mut self, _: &ZoomIn, window: &mut Window, cx: &mut Context<Self>) {
        Self::zoom_window(zoom::stepped(zoom::factor(), true), window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn zoom_out(&mut self, _: &ZoomOut, window: &mut Window, cx: &mut Context<Self>) {
        Self::zoom_window(zoom::stepped(zoom::factor(), false), window, cx);
    }

    /// Sets the zoom back to 1 and the text of the editors back to the size the settings say.
    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn reset_zoom(
        &mut self,
        _: &ResetZoom,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        vireo_ui::set_editor_font_offset(0.0, window, cx);
        Self::zoom_window(1.0, window, cx);
    }

    /// Zooms the whole window to `factor`, and keeps it in the settings file.
    fn zoom_window(factor: f32, window: &mut Window, cx: &mut Context<Self>) {
        let factor = vireo_ui::set_zoom(factor, cx);
        let mut settings = settings::settings(cx);
        settings.window.zoom = factor;
        cx.set_global(settings);
        Self::save_setting(
            "window.zoom",
            &serde_json::json!(f64::from((factor * 100.0).round()) / 100.0),
            window,
            cx,
        );
        cx.notify();
    }

    /// Makes the text of every editor in this window a point larger or smaller, for this session.
    pub(super) fn zoom_editor_font(inward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let step = if inward { FONT_STEP } else { -FONT_STEP };
        let offset = vireo_ui::editor_font_offset(window, cx) + step;
        vireo_ui::set_editor_font_offset(offset, window, cx);
        cx.notify();
    }
}
