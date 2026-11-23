//! The settings tab: opening and closing it, and keeping the workspace and
//! the tab in step with `settings.json`.

use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::component::notification::Notification;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Subscription, Window};

use super::{Workspace, is_dirty};
use crate::actions::OpenSettings;
use crate::settings::{Settings, settings_path};
use crate::settings_view::{SettingsEvent, SettingsView};

/// The open settings tab.
pub(super) struct SettingsTab {
    view: Entity<SettingsView>,
    /// Whether it is the tab showing.
    showing: bool,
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

    /// Shows the settings tab, opening it first when it is not open.
    pub(crate) fn show_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_settings(window, cx);
        if let Some(tab) = &mut self.settings {
            tab.showing = true;
        }
        let Some(view) = self.settings.as_ref().map(|tab| tab.view.clone()) else {
            return;
        };
        self.sync_settings_guard(cx);
        self.sync_diff(cx);
        self.focus_active(window, cx);
        // A search field that has never been drawn does not take focus, so
        // it is focused again once the tab is on screen.
        window.on_next_frame(move |window, cx| {
            view.update(cx, |view, cx| view.focus_search(window, cx));
        });
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Opens the settings tab behind the others when it is not open yet.
    pub(super) fn ensure_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.is_some() {
            return;
        }
        let view = cx.new(|cx| SettingsView::new(window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &SettingsEvent, window, cx| {
                let SettingsEvent::Written(text) = event;
                this.settings_written(text, window, cx);
            },
        );
        self.settings = Some(SettingsTab {
            view,
            showing: false,
            _events: events,
        });
        self.sync_settings_guard(cx);
        cx.notify();
    }

    /// Closes the settings tab; the file tab before it shows again.
    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SettingsTab {
            view,
            showing,
            _events: events,
        }) = self.settings.take()
        else {
            return;
        };
        // Changes still waiting for their pause are applied now, as the
        // view's own events can no longer reach the workspace.
        drop(events);
        let written = view.update(cx, SettingsView::flush);
        if let Some(text) = written {
            self.settings_written(&text, window, cx);
        }
        if showing {
            self.focus_active(window, cx);
        }
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Whether the settings tab is open.
    pub(crate) fn settings_open(&self) -> bool {
        self.settings.is_some()
    }

    /// Whether the settings tab is the one showing.
    pub(crate) fn settings_active(&self) -> bool {
        self.settings.as_ref().is_some_and(|tab| tab.showing)
    }

    /// Hands the window to the files' tabs.
    pub(super) fn leave_settings(&mut self) {
        if let Some(tab) = &mut self.settings {
            tab.showing = false;
        }
    }

    /// The settings tab, while it is the one showing.
    pub(super) fn active_settings(&self) -> Option<&Entity<SettingsView>> {
        self.settings
            .as_ref()
            .filter(|tab| tab.showing)
            .map(|tab| &tab.view)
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
        let unsaved = settings_path().is_some_and(|path| {
            self.items.iter().any(|item| {
                item.editor.read(cx).path() == Some(path.as_path()) && is_dirty(&item.editor, cx)
            })
        });
        tab.view
            .update(cx, |view, cx| view.set_json_unsaved(unsaved, cx));
    }

    /// The settings file was saved from an editor: the tab reads it again.
    pub(super) fn settings_file_saved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = &self.settings {
            tab.view.update(cx, |view, cx| view.reload(window, cx));
        }
        self.sync_settings_guard(cx);
    }

    /// The settings tab wrote the file: applies it as saving it from an
    /// editor does, without announcing it, and brings an open editor of
    /// the file up to date.
    fn settings_written(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match Settings::parse(text) {
            Ok(settings) => {
                settings.apply(cx);
                self.sync_outlines(window, cx);
                self.apply_view_settings(window, cx);
                self.apply_inlay_hints(window, cx);
            }
            Err(err) => {
                window.push_notification(
                    Notification::error(err).title("The settings file has a mistake"),
                    cx,
                );
            }
        }
        self.reload_settings_editor(window, cx);
        cx.notify();
    }

    /// Reloads the settings file's tab, unless it holds unsaved changes.
    fn reload_settings_editor(&self, window: &mut Window, cx: &mut App) {
        let Some(path) = settings_path() else {
            return;
        };
        let editor = self
            .items
            .iter()
            .map(|item| &item.editor)
            .find(|editor| editor.read(cx).path() == Some(path.as_path()))
            .filter(|editor| !is_dirty(editor, cx))
            .cloned();
        if let Some(editor) = editor {
            let _ = editor.update(cx, |view, cx| view.reload(window, cx));
        }
    }
}
