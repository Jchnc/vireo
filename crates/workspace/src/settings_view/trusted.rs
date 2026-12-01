//! The folders the user trusts as a list: each with its path and a button that stops trusting
//! it, and a button that adds one from the system's folder picker. The setting keeps them as a
//! list of paths, which is what this edits.

use std::path::{Path, PathBuf};

use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, Context, EventEmitter, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, Styled as _, Window, div,
};
use vireo_ui::list::ListRow;
use vireo_ui::zoom::zoomed;

use crate::trust;

/// What the list tells the page.
pub(super) enum TrustedFoldersEvent {
    /// The list changed; these are the paths the setting keeps.
    Changed(Vec<String>),
}

/// The list of folders the user trusts.
pub(crate) struct TrustedFoldersEditor {
    /// The paths, in the order the setting has them.
    list: Vec<String>,
}

impl EventEmitter<TrustedFoldersEvent> for TrustedFoldersEditor {}

impl TrustedFoldersEditor {
    pub(super) fn new() -> Self {
        Self { list: Vec::new() }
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

    /// One trusted folder: its name, and where it is.
    fn row(at: usize, written: &str, cx: &mut Context<Self>) -> AnyElement {
        let path = Path::new(written);
        let name = path.file_name().map_or_else(
            || written.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        );
        ListRow::new(("trusted-folder", at))
            .w_full()
            .clickable(false)
            .icon(IconName::ShieldCheck)
            .icon_color(cx.theme().success)
            .label(SharedString::from(name))
            .subtitle(SharedString::from(written.to_owned()))
            .actions([
                IconButton::new(("trusted-folder-remove", at), IconName::Trash)
                    .size(FieldSize::Small)
                    .tooltip("Stop trusting this folder")
                    .on_click(cx.listener(move |this, _, _, cx| this.remove(at, cx))),
            ])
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
            .map(|(at, written)| Self::row(at, written, cx))
            .collect();
        v_flex()
            .w_full()
            .gap_2()
            .child(if rows.is_empty() {
                div()
                    .text_size(zoomed(12.5))
                    .text_color(muted)
                    .child(
                        "No folder is trusted yet. Folders you trust from the bar that appears \
                         when you open one are listed here.",
                    )
                    .into_any_element()
            } else {
                v_flex().w_full().children(rows).into_any_element()
            })
            .child(
                h_flex().w_full().child(
                    Button::new("trusted-folders-add", "Add Folder…")
                        .kind(ButtonKind::Secondary)
                        .on_click(cx.listener(|_, _, _, cx| Self::choose(cx))),
                ),
            )
    }
}
