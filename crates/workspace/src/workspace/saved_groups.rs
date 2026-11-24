//! Keeping a tab group by name in the folder, and opening it again later.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{Context, Window};

use super::Workspace;
use crate::group::{GroupId, SavedGroup, TabGroupId};
use crate::group_actions::ReopenSavedGroup;
use crate::quick_input::{QuickInputOptions, QuickItem};

/// The files a picker shows of a group before it says how many more.
const SHOWN_FILES: usize = 3;

impl Workspace {
    /// The folder groups are kept in: the project's, or none for a window
    /// with no folder.
    fn groups_folder(&self) -> PathBuf {
        self.project_root()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// Keeps tab group `id` by name, with the files it holds, to be opened
    /// again with "Reopen Saved Group". A group kept under the same name is
    /// replaced.
    pub(crate) fn save_tab_group(
        &mut self,
        group: GroupId,
        id: TabGroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab_group) = self.tab_group(group, id).cloned() else {
            return;
        };
        let files: Vec<PathBuf> = self
            .group(group)
            .map(|group| group.tab_group_tabs(id).to_vec())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|key| self.editor_for(key))
            .filter_map(|editor| editor.read(cx).path().map(Path::to_path_buf))
            .collect();
        if files.is_empty() {
            window.push_notification(
                Notification::info("Only tabs of saved files can be kept in a group."),
                cx,
            );
            return;
        }
        let name = tab_group.title();
        let saved = SavedGroup {
            name: name.clone(),
            color: tab_group.color,
            icon: tab_group.icon,
            files,
        };
        let folder = self.groups_folder();
        self.remember_group(&folder, saved, cx);
        window.push_notification(
            Notification::success(format!("Saved the group “{name}”.")),
            cx,
        );
    }

    /// Offers the groups kept in the folder, and opens the one chosen as a
    /// tab group of the focused editor group.
    pub(super) fn reopen_saved_group(
        &mut self,
        _: &ReopenSavedGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = self.groups_folder();
        let saved = self.remembered_groups(&folder);
        if saved.is_empty() {
            window.push_notification(
                Notification::info(
                    "No saved groups yet. Save one from the menu of a group's label.",
                ),
                cx,
            );
            return;
        }
        let options = QuickInputOptions {
            placeholder: "Select a saved group to reopen".into(),
            items: saved.iter().map(item).collect(),
            empty_text: Some("No matching groups".into()),
            ..QuickInputOptions::default()
        };
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, _, chosen, _, window, cx| {
                if let Some(saved) = chosen.and_then(|at| saved.get(at)) {
                    this.open_saved_group(saved, window, cx);
                }
            },
        );
    }

    /// Opens the files of a kept group that still exist, and groups their
    /// tabs as it was.
    fn open_saved_group(
        &mut self,
        saved: &SavedGroup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let files: Vec<PathBuf> = saved
            .files
            .iter()
            .filter(|file| vireo_remote::is_remote_path(file) || file.is_file())
            .cloned()
            .collect();
        if files.is_empty() {
            window.push_notification(
                Notification::warning(format!("The files of “{}” are gone.", saved.name)),
                cx,
            );
            return;
        }
        let target = self.focused_group();
        self.reopen_tab_group(target, &files, saved.kept(), window, cx);
    }
}

/// A saved group as a row of the picker: its name, and its files.
fn item(saved: &SavedGroup) -> QuickItem {
    let names: Vec<String> = saved
        .files
        .iter()
        .filter_map(|file| file.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    let more = names.len().saturating_sub(SHOWN_FILES);
    let mut detail = names
        .iter()
        .take(SHOWN_FILES)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if more > 0 {
        let _ = write!(detail, " and {more} more");
    }
    QuickItem {
        label: saved.name.clone().into(),
        detail: detail.into(),
        tooltip: Some(names.join("\n").into()),
        ..QuickItem::default()
    }
}
