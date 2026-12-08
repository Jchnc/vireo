//! What a workspace does among other windows: opening folders in this
//! window or another, the window commands, and keeping up with settings
//! changed elsewhere.

use std::path::{Path, PathBuf};

use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::{Context, PathPromptOptions, Window};

use super::welcome::display_path;
use super::{Workspace, file_name};
use crate::actions::{CloseWindow, NewWindow, OpenFolder, OpenFolderInNewWindow, SwitchWindow};
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::windows;
use crate::workspace_file::is_workspace_file;

/// Characters of a folder's path shown beside its window in the list.
const DETAIL_WIDTH: usize = 56;
/// What a window with nothing open is called when listed.
const EMPTY_WINDOW: &str = "Empty Window";

impl Workspace {
    /// Whether the window has nothing open, so that a folder can take
    /// its place without anything being lost.
    pub(super) fn is_blank(&self) -> bool {
        self.projects.is_empty()
            && self.items.is_empty()
            && self.settings.is_none()
            && self.commit_graph.is_none()
    }

    /// What the window is called in the list of windows: its folder,
    /// else the file in front.
    pub(super) fn window_label(&self, cx: &Context<Self>) -> String {
        self.folder_name()
            .or_else(|| {
                self.active_editor()
                    .map(|editor| file_name(editor.read(cx).path()).to_string())
            })
            .unwrap_or_else(|| EMPTY_WINDOW.to_owned())
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn open_folder(
        &mut self,
        _: &OpenFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::choose_folder(false, window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn open_folder_in_new_window(
        &mut self,
        _: &OpenFolderInNewWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::choose_folder(true, window, cx);
    }

    /// Asks which folder to open and opens it, in a new window when
    /// `new_window` says so, else where the settings say.
    fn choose_folder(new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(root) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.place_folder_or_workspace(&root, new_window.then_some(true), window, cx);
            });
        })
        .detach();
    }

    /// Opens the folder or workspace file `root` in a window of its own, whatever the
    /// settings say; one another window has is shown there.
    pub(super) fn open_folder_in_new_window_at(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.place_folder_or_workspace(root, Some(true), window, cx);
    }

    /// Opens a folder or workspace file the user chose where the settings
    /// say: in this window, or a new one. One another window has is shown
    /// there.
    pub(super) fn open_chosen_folder(
        &mut self,
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.place_folder_or_workspace(root, None, window, cx);
    }

    /// Opens `root`, a folder or a workspace file, as the folders of this window,
    /// replacing the ones it has.
    pub(crate) fn open_folder_here(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_workspace_file(&root) {
            self.open_workspace_here(root, window, cx);
        } else {
            self.set_project(root, window, cx);
        }
        self.focus_active(window, cx);
    }

    /// Opens a folder or workspace file another launch of the application asked for, in place of
    /// what this window has open, after asking about what is not saved.
    pub(crate) fn open_requested_folder(
        &mut self,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_folders_with(root, window, cx);
    }

    /// Opens a file another launch of the application asked for.
    pub(crate) fn open_requested_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_path(path, window, cx);
    }

    /// Opens the folders among files dropped on the window, the first as
    /// the settings say and the others in windows of their own, and
    /// returns the files.
    pub(crate) fn open_dropped_folders(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PathBuf> {
        // An extension package is installed, after the question the install asks.
        let (packages, paths): (Vec<_>, Vec<_>) = paths
            .iter()
            .cloned()
            .partition(|path| vireo_extensions::is_package(path));
        for package in packages {
            Self::install_extension(package, window, cx);
        }
        let (folders, files): (Vec<_>, Vec<_>) = paths
            .into_iter()
            .partition(|path| path.is_dir() || is_workspace_file(path));
        for (index, folder) in folders.into_iter().enumerate() {
            self.place_folder_or_workspace(&folder, (index > 0).then_some(true), window, cx);
        }
        files
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    pub(super) fn new_window(&mut self, _: &NewWindow, _: &mut Window, cx: &mut Context<Self>) {
        windows::open_blank(cx);
    }

    /// Closes this window, asking about unsaved files first. Closing the
    /// last one ends the application.
    pub(super) fn close_window(
        &mut self,
        _: &CloseWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.should_close(window, cx) {
            window.remove_window();
        }
    }

    /// Lists the windows by their folders, the one used last first, and
    /// brings the chosen one forward.
    pub(super) fn switch_window(
        &mut self,
        _: &SwitchWindow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = windows::listing(cx);
        let home = vireo_platform::home_dir();
        let current = window.window_handle().window_id();
        let items = open
            .iter()
            .map(|(target, label, folder)| {
                let this_window = target.window.window_id() == current;
                // The color the window wears, which tells the rows apart as the windows are.
                let accent = if this_window {
                    self.accent_color(cx)
                } else {
                    target
                        .workspace
                        .read_with(cx, Workspace::accent_color)
                        .ok()
                        .flatten()
                };
                QuickItem {
                    icon: accent.is_none().then_some(IconName::AppWindow),
                    swatch: accent,
                    label: label.clone().into(),
                    detail: if this_window {
                        "This window".into()
                    } else {
                        folder
                            .as_ref()
                            .map(|folder| display_path(folder, home.as_deref(), DETAIL_WIDTH))
                            .unwrap_or_default()
                            .into()
                    },
                    ..QuickItem::default()
                }
            })
            .collect();
        let options = QuickInputOptions {
            placeholder: "Select a window to switch to".into(),
            items,
            empty_text: Some("No matching windows".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(options, window, cx, move |this, _, item, _, window, cx| {
            let Some((target, _, _)) = item.and_then(|index| open.get(index)) else {
                return;
            };
            if target.window.window_id() == window.window_handle().window_id() {
                this.focus_active(window, cx);
            } else {
                target.activate(cx);
            }
        });
    }
}
