//! The keyboard shortcuts tab: opening and closing it, handing it the
//! commands and their keys, and carrying out its changes to the key
//! bindings file.

use std::path::Path;

use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{App, AppContext as _, Context, Entity, Subscription, Window};
use vireo_ui::toast::Toast;

use super::{TabKey, Workspace, is_dirty};
use crate::actions::{OpenKeybindingsFile, ShowKeybindings};
use crate::group::Batch;
use crate::keybindings::{self, keybindings_path};
use crate::keymap::{self, Change};
use crate::shortcuts::{self, Row};
use crate::shortcuts_view::{ShortcutsEvent, ShortcutsView};

/// The file the exported shortcuts are suggested to be saved as.
const EXPORT_NAME: &str = "vireo-keyboard-shortcuts.md";

/// The open shortcuts tab.
pub(super) struct ShortcutsTab {
    view: Entity<ShortcutsView>,
    _events: Subscription,
}

impl Workspace {
    pub(super) fn show_keybindings(
        &mut self,
        _: &ShowKeybindings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_shortcuts(window, cx);
    }

    /// Shows the shortcuts tab in its group, opening it first when it is
    /// not open.
    pub(crate) fn show_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_shortcuts(window, cx);
        let Some(view) = self.shortcuts_view().cloned() else {
            return;
        };
        if let Some((group, index)) = self.area.groups.locate(&TabKey::Shortcuts) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.reveal_editor_area(cx);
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

    /// Opens the tab behind the others of the focused group when it is not
    /// open yet.
    fn ensure_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = &self.shortcuts {
            // The keys may have changed while the tab was out of sight.
            let rows = Self::shortcut_rows(cx);
            tab.view.update(cx, |view, cx| view.set_rows(rows, cx));
            return;
        }
        let rows = Self::shortcut_rows(cx);
        let view = cx.new(|cx| ShortcutsView::new(rows, window, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &ShortcutsEvent, window, cx| this.shortcuts_event(event, window, cx),
        );
        self.shortcuts = Some(ShortcutsTab {
            view,
            _events: events,
        });
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Shortcuts);
        cx.notify();
    }

    /// Closes the shortcuts tab; the tab next to it shows again.
    pub(crate) fn close_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let batch = self.area.closed.begin();
        self.close_shortcuts_in(batch, window, cx);
    }

    /// As [`Self::close_shortcuts`], as part of the closing step `batch`.
    pub(super) fn close_shortcuts_in(
        &mut self,
        batch: Batch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.shortcuts.take().is_none() {
            return;
        }
        self.remember_closed(batch, TabKey::Shortcuts, cx);
        self.remove_tab(TabKey::Shortcuts);
        self.groups_changed(window, cx);
    }

    /// Whether the shortcuts tab is the one showing in the focused group.
    pub(crate) fn shortcuts_active(&self) -> bool {
        self.area.groups.focused_group().active_tab() == Some(&TabKey::Shortcuts)
    }

    /// The shortcuts view, while its tab is open.
    pub(super) fn shortcuts_view(&self) -> Option<&Entity<ShortcutsView>> {
        self.shortcuts.as_ref().map(|tab| &tab.view)
    }

    /// The shortcuts view, while its tab is the one showing in the focused
    /// group.
    pub(super) fn active_shortcuts(&self) -> Option<&Entity<ShortcutsView>> {
        self.shortcuts_active().then(|| self.shortcuts_view())?
    }

    /// Every command with the keys it runs on now.
    fn shortcut_rows(cx: &App) -> Vec<Row> {
        let text = keybindings_path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        shortcuts::rows(
            Self::shortcut_commands(cx),
            keybindings::bound(cx),
            &keybindings::touched(&text),
        )
    }

    /// Hands the tab the keys now in effect, after they changed.
    pub(super) fn refresh_shortcuts(&self, cx: &mut Context<Self>) {
        if let Some(tab) = &self.shortcuts {
            let rows = Self::shortcut_rows(cx);
            tab.view.update(cx, |view, cx| view.set_rows(rows, cx));
        }
    }

    fn shortcuts_event(
        &mut self,
        event: &ShortcutsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ShortcutsEvent::Change(changes) => self.change_keybindings(changes, window, cx),
            ShortcutsEvent::OpenFile => {
                self.open_keybindings_file(&OpenKeybindingsFile, window, cx);
            }
            ShortcutsEvent::Export(text) => Self::export_shortcuts(text.clone(), window, cx),
            ShortcutsEvent::Moved => self.request_nav_sync(cx),
        }
    }

    /// Whether an editor holds changes to the file at `path` that are not saved.
    fn has_unsaved_changes(&self, path: &Path, cx: &App) -> bool {
        self.items
            .iter()
            .any(|item| item.editor.read(cx).path() == Some(path) && is_dirty(&item.editor, cx))
    }

    /// Makes `changes` to the key bindings file, applies it to the key map
    /// and shows the result in the tab.
    fn change_keybindings(
        &mut self,
        changes: &[Change],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = keybindings_path() else {
            window.push_notification(Toast::error("There is no configuration folder."), cx);
            return;
        };
        if self.has_unsaved_changes(&path, cx) {
            window.push_notification(
                Toast::warning(
                    "Save or close keybindings.json first, so its changes are not lost.",
                )
                .title("The key bindings file has unsaved changes"),
                cx,
            );
            return;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_else(|_| keymap::TEMPLATE.to_owned());
        let written = keymap::apply_changes(&text, changes).and_then(|edited| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            std::fs::write(&path, &edited).map_err(|err| err.to_string())?;
            Ok(edited)
        });
        match written {
            Ok(edited) => {
                let problems = keybindings::reload(&edited, cx);
                self.reload_settings_editor(&path, window, cx);
                if !problems.is_empty() {
                    window.push_notification(
                        super::preferences::problems_notification(&problems),
                        cx,
                    );
                }
                self.refresh_shortcuts(cx);
            }
            Err(err) => window.push_notification(
                Toast::error(err).title("The shortcuts were not changed"),
                cx,
            ),
        }
    }

    /// Asks where to save the Markdown document and writes it there.
    fn export_shortcuts(text: String, window: &mut Window, cx: &mut Context<Self>) {
        let directory = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&directory, Some(EXPORT_NAME));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let _ = this.update_in(cx, |_, window, cx| {
                let toast = match std::fs::write(&path, text) {
                    Ok(()) => {
                        Toast::success(path.display().to_string()).title("Shortcuts exported")
                    }
                    Err(err) => {
                        Toast::error(err.to_string()).title("The shortcuts were not exported")
                    }
                };
                window.push_notification(toast, cx);
            });
        })
        .detach();
    }
}
