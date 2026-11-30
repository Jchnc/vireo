//! The settings tab: opening and closing it, and keeping the workspace and
//! the tab in step with `settings.json` and the folder's own settings file.

use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Subscription, Window};

use super::{TabKey, Workspace, is_dirty};
use crate::actions::OpenSettings;
use crate::group::Batch;
use crate::settings::settings_path;
use crate::settings_view::{SettingsEvent, SettingsView, Target};

/// The open settings tab.
pub(super) struct SettingsTab {
    view: Entity<SettingsView>,
    _events: Subscription,
}

impl Workspace {
    pub(super) fn open_settings(
        &mut self,
        _: &OpenSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_settings(window, cx);
    }

    /// Shows the settings tab in its group, opening it first when it is not
    /// open.
    pub(crate) fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_settings(window, cx);
        let Some(view) = self.settings.as_ref().map(|tab| tab.view.clone()) else {
            return;
        };
        if let Some((group, index)) = self.area.groups.locate(&TabKey::Settings) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.sync_settings_guard(cx);
        self.sync_diff(window, cx);
        self.focus_active(window, cx);
        self.request_nav_sync(cx);
        // A search field that has never been drawn does not take focus, so
        // it is focused again once the tab is on screen.
        window.on_next_frame(move |window, cx| {
            view.update(cx, |view, cx| view.focus_search(window, cx));
        });
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Opens the settings tab behind the others of the focused group when it
    /// is not open yet.
    pub(super) fn ensure_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        self.settings = Some(self.new_settings_tab(window, cx));
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Settings);
        self.sync_settings_guard(cx);
        cx.notify();
    }

    fn new_settings_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> SettingsTab {
        let folder = self.local_folder().map(std::path::Path::to_path_buf);
        let view = cx.new(|cx| SettingsView::new(folder, window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| match event {
                SettingsEvent::Written { target, text } => {
                    this.settings_written(*target, text, window, cx);
                }
                SettingsEvent::Moved => this.request_nav_sync(cx),
            },
        );
        SettingsTab {
            view,
            _events: events,
        }
    }

    /// Builds the open settings tab again, for the settings that extensions declare changed: its
    /// rows are made when it opens.
    pub(super) fn rebuild_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = &self.settings else {
            return;
        };
        // The new tab opens where the person was, not on the first page.
        let (page, search) = tab.view.read(cx).place(cx);
        self.flush_settings(cx);
        let rebuilt = self.new_settings_tab(window, cx);
        rebuilt
            .view
            .update(cx, |view, cx| view.show_page(page, &search, window, cx));
        self.settings = Some(rebuilt);
        self.sync_settings_guard(cx);
        cx.notify();
    }

    /// Closes the settings tab; the tab next to it shows again.
    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.area.closed.begin();
        self.close_settings_in(batch, window, cx);
    }

    /// As [`Self::close_settings`], as part of the closing step `batch`.
    pub(super) fn close_settings_in(
        &mut self,
        batch: Batch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(SettingsTab {
            view,
            _events: events,
        }) = self.settings.take()
        else {
            return;
        };
        self.remember_closed(batch, TabKey::Settings, cx);
        self.remove_tab(TabKey::Settings);
        // Changes still waiting for their pause are applied now, as the
        // view's own events can no longer reach the workspace.
        drop(events);
        let written = view.update(cx, SettingsView::flush);
        if let Some((target, text)) = written {
            self.settings_written(target, &text, window, cx);
        }
        self.groups_changed(window, cx);
    }

    /// Whether the settings tab is open.
    pub(crate) fn settings_open(&self) -> bool {
        self.settings.is_some()
    }

    /// Whether the settings tab is the one showing in the focused group.
    pub(crate) fn settings_active(&self) -> bool {
        self.area.groups.focused_group().active_tab() == Some(&TabKey::Settings)
    }

    /// The settings view, while the tab is open.
    pub(super) fn settings_view(&self) -> Option<&Entity<SettingsView>> {
        self.settings.as_ref().map(|tab| &tab.view)
    }

    /// The settings tab, while it is the one showing in the focused group.
    pub(super) fn active_settings(&self) -> Option<&Entity<SettingsView>> {
        self.settings_active().then(|| self.settings_view())?
    }

    /// Writes the changes the settings tab still holds back.
    pub(super) fn flush_settings(&self, cx: &mut Context<Self>) {
        if let Some(tab) = &self.settings {
            tab.view.update(cx, |view, cx| {
                view.flush(cx);
            });
        }
    }

    /// Tells the settings tab whether an editor holds unsaved changes to
    /// the settings file, which its writes would overwrite.
    pub(super) fn sync_settings_guard(&self, cx: &mut Context<Self>) {
        let Some(tab) = &self.settings else {
            return;
        };
        let unsaved = |path: Option<std::path::PathBuf>| {
            path.is_some_and(|path| {
                self.items.iter().any(|item| {
                    item.editor.read(cx).path() == Some(path.as_path())
                        && is_dirty(&item.editor, cx)
                })
            })
        };
        let user = unsaved(settings_path());
        let folder = unsaved(self.folder_settings_file());
        tab.view
            .update(cx, |view, cx| view.set_json_unsaved(user, folder, cx));
    }

    /// The settings file was saved from an editor: the tab reads it again.
    pub(super) fn settings_file_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = &self.settings {
            tab.view.update(cx, |view, cx| view.reload(window, cx));
        }
        self.sync_settings_guard(cx);
    }

    /// The settings tab wrote a file: applies it as saving it from an
    /// editor does, without announcing it, and brings an open editor of
    /// the file up to date.
    fn settings_written(
        &mut self,
        target: Target,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_written_settings(target, text, window, cx);
        let path = match target {
            Target::User => settings_path(),
            Target::Folder => self.folder_settings_file(),
        };
        if let Some(path) = path {
            self.reload_settings_editor(&path, window, cx);
        }
        cx.notify();
    }

    /// Reloads the tab of the settings file at `path`, unless it holds
    /// unsaved changes.
    pub(super) fn reload_settings_editor(
        &self,
        path: &std::path::Path,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = self
            .items
            .iter()
            .map(|item| &item.editor)
            .find(|editor| editor.read(cx).path() == Some(path))
            .filter(|editor| !is_dirty(editor, cx))
            .cloned();
        if let Some(editor) = editor {
            let _ = editor.update(cx, |view, cx| view.reload(window, cx));
        }
    }
}
