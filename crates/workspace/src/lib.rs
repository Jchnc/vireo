//! Main window: title bar, tabs of open files and status bar, plus file
//! commands.

#![warn(missing_docs)]

mod actions;
mod bottom_tabs;
mod branch_summary;
mod breadcrumbs;
mod commit_graph;
mod diff_view;
mod drag;
mod explain_panel;
mod extensions;
mod file_icons;
mod go_to;
mod group;
mod group_actions;
mod keybindings;
mod keymap;
mod local_history;
mod markdown_preview;
mod menus;
mod nav_history;
mod perf_overlay;
mod persist;
mod problems_panel;
mod project_panel;
mod quick_input;
mod scm_panel;
mod search_panel;
mod session;
mod settings;
mod settings_view;
mod snippets;
mod status_bar;
mod tab_bar;
mod tasks;
mod terminal_panel;
mod testing;
mod testing_panel;
mod view_state;
mod workspace;

use std::path::PathBuf;

use anyhow::Result;
use vireo_ui::gpui::base::Root;
use vireo_ui::gpui::component::TitleBar;
use vireo_ui::gpui::{
    App, AppContext as _, Bounds, WindowBounds, WindowHandle, WindowOptions, px, size,
};
use vireo_ui::{ActiveVireoTheme as _, window_background};

pub use extensions::{extensions_dir, load_extensions};
pub use settings::{Settings, settings_path};
pub use tasks::cargo_task::run as run_cargo_task;
pub use workspace::Workspace;

/// Registers workspace and editor key bindings. Call once at startup.
pub fn init(cx: &mut App) {
    let (settings, problem) = Settings::load();
    if let Some(problem) = problem {
        tracing::warn!("settings.json has a mistake, using defaults: {problem}");
    }
    file_icons::install(&settings.workbench.icon_theme, cx);
    settings.apply(cx);
    vireo_editor_view::init(cx);
    actions::init(cx);
    group_actions::init(cx);
    tab_bar::init(cx);
    project_panel::init(cx);
    go_to::init(cx);
    search_panel::init(cx);
    diff_view::init(cx);
    commit_graph::init(cx);
    markdown_preview::init(cx);
    explain_panel::init(cx);
    quick_input::init(cx);
    terminal_panel::init(cx);
    // Last, so that every default binding is in place to override.
    keybindings::init(cx);
    vireo_ui::menu::set_shortcut_lookup(keybindings::shortcut, cx);
}

/// Opens the main window, centered on the primary display, editing `path`
/// or a new untitled file.
pub fn open_main_window(path: Option<PathBuf>, cx: &mut App) -> Result<WindowHandle<Root>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.0), px(800.0)),
            cx,
        ))),
        window_min_size: Some(size(px(480.0), px(320.0))),
        window_background: window_background(cx.vireo_theme()),
        app_id: Some("vireo".to_owned()),
        ..TitleBar::window_options()
    };
    let window = cx.open_window(options, |window, cx| {
        let workspace = cx.new(|cx| Workspace::new(path, window, cx));
        cx.new(|cx| Root::new(workspace, window, cx))
    })?;
    Ok(window)
}
