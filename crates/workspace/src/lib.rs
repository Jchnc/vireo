//! Main window: title bar, tabs of open files and status bar, plus file
//! commands.

#![warn(missing_docs)]

mod accent;
mod actions;
mod bookmarks;
mod bookmarks_panel;
mod bottom_tabs;
mod branch_summary;
mod breadcrumbs;
mod browser;
mod card;
mod chirp;
mod commit_graph;
mod config_problems;
mod connection_export;
mod connection_form;
mod connection_import;
mod connections;
mod debug;
mod debug_console;
mod debug_panel;
mod debug_toolbar;
mod diff_view;
mod drag;
mod edit_plan;
mod edit_preview;
mod explain_panel;
mod extension_keys;
mod extension_monitor;
mod extension_page;
mod extension_views;
mod extensions;
mod extensions_panel;
mod file_icons;
mod ghost;
mod go_to;
mod group;
mod group_actions;
mod hints;
mod json_tree;
mod jsonc;
mod keybindings;
mod keymap;
mod local_history;
mod markdown_preview;
mod menus;
mod native_menu;
mod nav_history;
mod path_drop;
mod perf_overlay;
mod perf_run;
mod persist;
mod problems_panel;
mod profile;
mod profile_dialog;
mod project_panel;
mod quick_input;
mod remote_panel;
mod roots;
mod scm_panel;
mod scratchpad;
mod search_panel;
mod secret_field;
mod session;
mod settings;
mod settings_view;
mod shortcuts;
mod shortcuts_view;
mod sidebar_views;
mod snippets;
mod status_bar;
mod suggest;
mod tab_bar;
mod tasks;
mod terminal_panel;
mod testing;
mod testing_panel;
mod tree_guides;
mod trust;
mod updates;
mod user_folder;
mod view_state;
mod web_panel;
mod windows;
mod workspace;
mod workspace_file;

use vireo_ui::gpui::App;

pub use extensions::{extensions_dir, load_extensions, profiles as extension_profiles};
pub use settings::{Settings, settings_path};
pub use tasks::cargo_task::run as run_cargo_task;

/// Runs this program as the debug adapter of the Java virtual machine, when `args` ask for it,
/// which is how the debugger starts it; the code it exits with, or `None` for any other start.
pub fn run_jvm_adapter(args: &[std::ffi::OsString]) -> Option<i32> {
    (args.first()? == vireo_dap::adapter::JVM_ADAPTER_FLAG).then(vireo_jvm::adapter::serve_stdio)
}

/// Runs this program as the launcher of a Java or Kotlin program, when `args` ask for it, which
/// is how a terminal task starts one that no build tool runs by itself; the code it exits with, or
/// `None` for any other start.
pub fn run_jvm_program(args: &[std::ffi::OsString]) -> Option<i32> {
    if args.first()? != vireo_jvm::launcher::FLAG {
        return None;
    }
    match jvm_cache_dir() {
        Ok(cache) => vireo_jvm::launcher::run(args, &cache),
        Err(error) => {
            eprintln!("Cannot keep what is built for the program: {error}");
            Some(1)
        }
    }
}

/// Runs `vireo ext ...`, the commands that create, check, package and publish extensions, when
/// `args` ask for it; the code it exits with, or `None` for any other start.
pub fn run_extensions_cli(args: &[std::ffi::OsString]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    if first != vireo_cli::EXTENSIONS_COMMAND {
        return None;
    }
    vireo_platform::console::attach_parent();
    let publishing = rest.first().is_some_and(|command| {
        vireo_gallery::cli::COMMANDS
            .iter()
            .any(|known| command == known)
    });
    Some(if publishing {
        vireo_gallery::cli::run(rest)
    } else {
        vireo_extensions::cli::run(rest)
    })
}

/// Runs `vireo update`, which looks for a newer version, downloads it and installs it from a
/// terminal, when `args` ask for it; the code it exits with, or `None` for any other start.
pub fn run_update_cli(args: &[std::ffi::OsString]) -> Option<i32> {
    let (first, rest) = args.split_first()?;
    if first != vireo_cli::UPDATE_COMMAND {
        return None;
    }
    vireo_platform::console::attach_parent();
    Some(vireo_update::cli::run(
        rest,
        updates::command_line_defaults(),
    ))
}

/// Where what is learned of a Java or Kotlin project and what is built without a build tool are
/// kept.
///
/// What is kept there is run later, so without a configuration folder of the person it is a
/// folder of their own and not one in the temporary folder that everyone shares.
pub(crate) fn jvm_cache_dir() -> std::io::Result<std::path::PathBuf> {
    if let Some(config) = vireo_platform::config_dir() {
        return Ok(config.join("jvm"));
    }
    let folder = vireo_platform::private::user_dir("jvm");
    vireo_platform::private::make_private_dir(&folder)?;
    Ok(folder)
}
pub use perf_run::start_if_asked as run_perf_script;
pub use windows::{open_requested, open_startup_windows, open_urls};
pub use workspace::Workspace;

/// How long the end of the application waits for the debug adapters to end.
const ADAPTER_GRACE: std::time::Duration = std::time::Duration::from_secs(4);

/// Ends the debug adapters that still run, once the application has quit: the ones whose end
/// the closing of a window began, which the end of the process would cut short, and those of a
/// session that was open. Waits for them, but not for long.
pub fn end_debug_adapters() {
    vireo_dap::end_adapters(ADAPTER_GRACE);
}

/// Registers workspace and editor key bindings. Call once at startup.
pub fn init(cx: &mut App) {
    windows::init(cx);
    updates::init(cx);
    let text = settings_path().and_then(|path| std::fs::read_to_string(path).ok());
    settings::layers::apply_user_file_at_startup(text.as_deref(), cx);
    let icon_theme = settings::settings(cx).workbench.icon_theme.clone();
    file_icons::install(&icon_theme, cx);
    vireo_editor_view::init(cx);
    actions::init(cx);
    group_actions::init(cx);
    tab_bar::init(cx);
    project_panel::init(cx);
    extension_views::init(cx);
    debug_panel::init(cx);
    go_to::init(cx);
    search_panel::init(cx);
    diff_view::init(cx);
    commit_graph::init(cx);
    markdown_preview::init(cx);
    browser::init(cx);
    chirp::init(cx);
    explain_panel::init(cx);
    scratchpad::init(cx);
    remote_panel::init(cx);
    extensions_panel::init(cx);
    quick_input::init(cx);
    connection_import::init(cx);
    connections::watch(cx);
    workspace::init_links(cx);
    terminal_panel::init(cx);
    // Last, so that every default binding is in place to override.
    keybindings::init(cx);
    vireo_ui::menu::set_shortcut_lookup(keybindings::shortcut, cx);
    // After the keys, which the system's menus show beside their commands.
    native_menu::init(cx);
}
