//! A list of folders the user answered for, as the settings page shows it: each with its path
//! and a button that takes it off the list. The folders the user trusts can also be added from
//! the system's folder picker; the ones kept restricted are only ever added by the bar that asks.
//! The setting keeps them as a list of paths, which is what this edits.

use std::path::{Path, PathBuf};

use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, EventEmitter, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Window, div,
};
use vireo_ui::list::ListRow;
use vireo_ui::zoom::zoomed;

use crate::settings::catalogue::FolderList;
use crate::trust;

/// What the list tells the page.
pub(super) enum TrustedFoldersEvent {
    /// The list changed; these are the paths the setting keeps.
    Changed(Vec<String>),
}

/// The list of folders the user trusts, or the one of the folders kept restricted.
pub(crate) struct TrustedFoldersEditor {
    kind: FolderList,
    /// The paths, in the order the setting has them.
    list: Vec<String>,
}

impl EventEmitter<TrustedFoldersEvent> for TrustedFoldersEditor {}

impl TrustedFoldersEditor {
    pub(super) fn new(kind: FolderList) -> Self {
        Self {
            kind,
            list: Vec::new(),
        }
    }

    /// Takes in the list the setting has, which changes when the file does.
    pub(super) fn set_list(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        if list != self.list {
            self.list = list;
            cx.notify();
        }
    }

    /// Asks which folders to trust, and adds them.
    fn choose(cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| this.add(&paths, cx));
        })
        .detach();
    }

    fn add(&mut self, folders: &[PathBuf], cx: &mut Context<Self>) {
        let list = folders.iter().fold(self.list.clone(), |list, folder| {
            trust::trusting(&list, folder)
        });
        if list != self.list {
            self.list = list;
            self.changed(cx);
        }
    }

    fn remove(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.list.get(at) {
            self.list = trust::forgetting(&self.list, entry);
            self.changed(cx);
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.emit(TrustedFoldersEvent::Changed(self.list.clone()));
        cx.notify();
    }

    /// One folder of the list: its name, and where it is.
    fn row(&self, at: usize, written: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = Path::new(written);
        let name = path.file_name().map_or_else(
            || written.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        let (icon, color, tip) = match self.kind {
            FolderList::Trusted => (
                IconName::ShieldCheck,
                cx.theme().success,
                "Stop trusting this folder",
            ),
            FolderList::KeptRestricted => (
                IconName::ShieldAlert,
                cx.theme().warning,
                "Ask about this folder again",
            ),
        };
        let (row, remove) = self.kind.ids();
        ListRow::new((row, at))
            .w_full()
            .clickable(false)
            .icon(icon)
            .icon_color(color)
            .label(SharedString::from(name))
            .subtitle(SharedString::from(written.to_owned()))
            .actions([IconButton::new((remove, at), IconName::Trash)
                .size(FieldSize::Small)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, _, cx| this.remove(at, cx)))])
            .into_any_element()
    }
}

impl Render for TrustedFoldersEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let rows: Vec<AnyElement> = self
            .list
            .clone()
            .iter()
            .enumerate()
            .map(|(at, written)| self.row(at, written, cx))
            .collect();
        v_flex()
            .w_full()
            .gap_2()
            .child(if rows.is_empty() {
                div()
                    .text_size(zoomed(12.5))
                    .text_color(muted)
                    .child(match self.kind {
                        FolderList::Trusted => {
                            "No folder is trusted yet. Folders you trust from the bar that \
                             appears when you open one are listed here."
                        }
                        FolderList::KeptRestricted => {
                            "No folder is kept restricted. Folders you answer Keep Restricted \
                             for are listed here."
                        }
                    })
                    .into_any_element()
            } else {
                v_flex().w_full().children(rows).into_any_element()
            })
            .when(self.kind == FolderList::Trusted, |list| {
                list.child(
                    h_flex().w_full().child(
                        Button::new("trusted-folders-add", "Add Folder…")
                            .kind(ButtonKind::Secondary)
                            .on_click(cx.listener(|_, _, _, cx| Self::choose(cx))),
                    ),
                )
            })
    }
}

impl FolderList {
    /// The element ids of a row and of its button, which differ between the lists so that both
    /// can be on one page.
    fn ids(self) -> (&'static str, &'static str) {
        match self {
            Self::Trusted => ("trusted-folder", "trusted-folder-remove"),
            Self::KeptRestricted => ("kept-folder", "kept-folder-remove"),
        }
    }
}
