//! Main window: title bar, sidebar, editor area and status bar.

#![warn(missing_docs)]

use anyhow::Result;
use vireo_ui::gpui::component::{
    ActiveTheme as _, TitleBar, h_flex, status_bar::StatusBar, v_flex,
};
use vireo_ui::gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _,
    Window, WindowBounds, WindowHandle, WindowOptions, div, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, color, window_background};

const SIDEBAR_WIDTH: f32 = 240.0;

/// Root view of a Vireo window.
pub struct Workspace;

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let editor_background = color(cx.vireo_theme().colors.editor_background);

        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                TitleBar::new().child(
                    div()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child("Vireo"),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .w(px(SIDEBAR_WIDTH))
                            .h_full()
                            .flex_none()
                            .bg(theme.sidebar)
                            .border_r_1()
                            .border_color(theme.sidebar_border)
                            .px_3()
                            .py_2()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("EXPLORER"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("No folder open"),
                            ),
                    )
                    .child(div().flex_1().h_full().bg(editor_background)),
            )
            .child(StatusBar::new())
    }
}

/// Opens the main window, centered on the primary display.
pub fn open_main_window(cx: &mut App) -> Result<WindowHandle<vireo_ui::gpui::base::Root>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.0), px(800.0)),
            cx,
        ))),
        window_min_size: Some(size(px(640.0), px(400.0))),
        window_background: window_background(cx.vireo_theme()),
        app_id: Some("vireo".to_owned()),
        ..TitleBar::window_options()
    };
    let window = cx.open_window(options, |window, cx| {
        let workspace = cx.new(|_| Workspace);
        cx.new(|cx| vireo_ui::gpui::base::Root::new(workspace, window, cx))
    })?;
    Ok(window)
}
