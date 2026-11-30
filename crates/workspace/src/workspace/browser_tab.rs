//! The browser tabs of the window: opening, showing and closing them, and
//! what the rest of the window tells them: which are in sight, which keys are
//! Vireo's, and which files changed.

use vireo_ui::gpui::{AppContext as _, Context, Entity, EntityId, Subscription, Window};
use vireo_webview::WebView;
use vireo_webview::address;
use vireo_webview::device::{self, Saved};

use super::{TabKey, Workspace};
use crate::actions::{NewBrowserTab, OpenInBrowser};
use crate::browser::{self, BrowserEvent, BrowserView};
use crate::group::{Batch, GroupId};

/// An open browser tab.
pub(super) struct BrowserTab {
    pub(super) view: Entity<BrowserView>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    /// Opens `url` in a new tab of the focused group, or an empty tab with the
    /// address bar to type in, and shows it. Returns the tab's id.
    pub(crate) fn open_browser(
        &mut self,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let live_reload = self.window_settings.workbench.browser_live_reload;
        let devices = device::tidy(&self.window_settings.workbench.browser_devices);
        let view = cx.new(|cx| BrowserView::new(url, live_reload, devices, window, cx));
        let id = view.entity_id();
        view.read(cx).set_chords(browser::interface_chords(cx));
        let events = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &BrowserEvent, window, cx| match event {
                BrowserEvent::NewTab(url) => {
                    this.open_browser(Some(url.clone()), window, cx);
                }
                BrowserEvent::Close => this.close_browser(view.entity_id(), window, cx),
                BrowserEvent::Navigated => this.save_session(cx),
                BrowserEvent::Devices(devices) => this.save_devices(devices, window, cx),
            },
        );
        // The title, the icon and the loading mark are in the tab strip.
        let redraw = cx.observe(&view, |_, _, cx| cx.notify());
        self.browsers.push(BrowserTab {
            view,
            _subscriptions: vec![events, redraw],
        });
        let key = TabKey::Browser(id);
        self.area.groups.append(self.area.groups.focused(), key);
        if let Some((group, index)) = self.area.groups.locate(&key) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.groups_changed(window, cx);
        id
    }

    /// Keeps the devices saved for responsive mode in the settings file, and shows them in every
    /// tab.
    fn save_devices(&mut self, devices: &[Saved], window: &mut Window, cx: &mut Context<Self>) {
        self.window_settings.workbench.browser_devices = devices.to_vec();
        Self::save_setting(
            "workbench.browser_devices",
            &serde_json::to_value(devices).unwrap_or_default(),
            window,
            cx,
        );
        self.sync_browser_devices(cx);
    }

    /// Gives every browser tab the devices the settings save.
    pub(super) fn sync_browser_devices(&self, cx: &mut Context<Self>) {
        let devices = device::tidy(&self.window_settings.workbench.browser_devices);
        for tab in &self.browsers {
            tab.view
                .update(cx, |view, cx| view.set_devices(devices.clone(), cx));
        }
    }

    pub(super) fn new_browser_tab(
        &mut self,
        _: &NewBrowserTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_browser(None, window, cx);
    }

    pub(super) fn open_in_browser(
        &mut self,
        _: &OpenInBrowser,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_active_file_in_browser(window, cx);
    }

    /// Shows the browser tab that is the active one of `group`.
    pub(super) fn show_browser(
        &mut self,
        group: GroupId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_group(group, window, cx);
        self.focus_active(window, cx);
    }

    /// The browser tab `key` names, if it is one.
    pub(crate) fn browser_for(&self, key: TabKey) -> Option<&Entity<BrowserView>> {
        let TabKey::Browser(id) = key else {
            return None;
        };
        self.browsers
            .iter()
            .map(|tab| &tab.view)
            .find(|view| view.entity_id() == id)
    }

    /// The browser tab showing in the focused group.
    pub(super) fn active_browser(&self) -> Option<&Entity<BrowserView>> {
        self.browser_for(*self.area.groups.focused_group().active_tab()?)
    }

    /// Closes the browser tab `id`; the tab next to it shows again.
    pub(crate) fn close_browser(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let batch = self.area.closed.begin();
        self.close_browsers_in(batch, &[TabKey::Browser(id)], window, cx);
    }

    /// Closes those of `keys` that are browser tabs and not locked, as part
    /// of the closing step `batch`.
    pub(super) fn close_browsers_in(
        &mut self,
        batch: Batch,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let closing: Vec<TabKey> = keys
            .iter()
            .copied()
            .filter(|key| matches!(key, TabKey::Browser(_)) && !self.area.groups.is_locked(key))
            .collect();
        if closing.is_empty() {
            return;
        }
        for key in closing {
            self.remember_closed(batch, key, cx);
            self.remove_tab(key);
            if let TabKey::Browser(id) = key {
                self.browsers.retain(|tab| tab.view.entity_id() != id);
            }
        }
        self.groups_changed(window, cx);
    }

    /// Hides the pages that are not in sight: those of tabs behind another,
    /// and all of them while something else fills the editor area. Their
    /// windows belong to the system, so drawing less does not hide them.
    pub(super) fn hide_unseen_browsers(&self, cx: &mut Context<Self>) {
        let shown: Vec<TabKey> = if self.panel_fills() || self.is_visiting_welcome() {
            Vec::new()
        } else {
            self.area
                .groups
                .ids()
                .into_iter()
                .filter_map(|id| self.group(id)?.active_tab().copied())
                .collect()
        };
        for tab in &self.browsers {
            if !shown.contains(&TabKey::Browser(tab.view.entity_id())) {
                hide(tab.view.read(cx).webview());
            }
        }
    }

    /// Tells the pages which keys are Vireo's, after the key map changed.
    pub(super) fn refresh_browser_chords(&self, cx: &mut Context<Self>) {
        let chords = browser::interface_chords(cx);
        for tab in &self.browsers {
            tab.view.read(cx).set_chords(chords.clone());
        }
        self.refresh_panel_chords(cx);
    }

    /// Reloads the pages of the tabs that follow the files, after files of
    /// the folders changed.
    pub(super) fn browsers_files_changed(
        &self,
        changes: &[vireo_project::PathChange],
        cx: &mut Context<Self>,
    ) {
        let relevant = changes.iter().any(|change| {
            !change.path.components().any(|part| {
                matches!(
                    part.as_os_str().to_str(),
                    Some(".git" | "node_modules" | "target")
                )
            })
        });
        if !relevant {
            return;
        }
        for tab in &self.browsers {
            tab.view.update(cx, BrowserView::changed_on_disk);
        }
    }

    /// Opens the page of the active file in a browser tab: a web page is shown as
    /// itself, and the others by the address of the folder's server when there is one.
    pub(super) fn open_active_file_in_browser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let url = self
            .active_editor()
            .and_then(|editor| editor.read(cx).path().map(std::path::Path::to_path_buf))
            .and_then(|path| address::file_url(&path));
        match url {
            Some(url) => {
                self.open_link_in(vireo_webview::route::Place::Vireo, url.as_str(), window, cx);
            }
            None => {
                self.open_browser(None, window, cx);
            }
        }
    }
}

/// Takes the page window of a tab out of sight.
fn hide(webview: &WebView) {
    webview.hide();
}
