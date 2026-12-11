//! The Extensions view of a window and what its buttons ask for: installing from a file or a
//! folder, switching, reloading and removing, and the pages of single extensions.

use std::collections::BTreeMap;
use std::path::PathBuf;

use vireo_extensions::{PackageError, Prepared, prepare};
use vireo_ui::confirm::{Kind, Prompt, alert, confirm};
use vireo_ui::form::ButtonKind;
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EntityId, InteractiveElement as _,
    IntoElement as _, PathPromptOptions, SharedString, Subscription, Window,
};
use vireo_ui::toast::Toast;

use super::sidebar::SidebarView;
use super::{TabKey, Workspace};
use crate::actions::{
    InstallExtensionFromFile, InstallExtensionFromFolder, ShowExtensions, ShowRunningExtensions,
};
use crate::extension_monitor::{ExtensionMonitor, MonitorEvent};
use crate::extension_page::{ExtensionPage, PageEvent};
use crate::extensions::{self, Item, catalog::Origin, details};
use crate::extensions_panel::{ExtensionsEvent, ExtensionsPanel};
use crate::group::Batch;

/// What a window keeps of the Extensions view.
pub(super) struct ExtensionsState {
    /// The sidebar view that lists the extensions.
    pub(super) panel: Entity<ExtensionsPanel>,
    /// The open pages of single extensions.
    pages: Vec<PageTab>,
    /// The page that lists what the running extensions do, when it is open.
    monitor: Option<MonitorTab>,
    /// The tabs of the pages extensions fill.
    pub(super) surfaces: Vec<super::pages::SurfaceTab>,
    /// What watches the files those tabs edit that are outside the open folders.
    pub(super) outside: super::surface_watch::OutsideWatch,
    /// What follows the web pages of those tabs.
    pub(super) web_events: Vec<Subscription>,
    /// What is wrong in the extensions under development, as the Problems panel lists it.
    pub(super) problems: BTreeMap<PathBuf, Vec<crate::problems_panel::Problem>>,
    pub(super) raw_problems: Vec<(PathBuf, Vec<extensions::Problem>)>,
    _events: Subscription,
}

struct PageTab {
    view: Entity<ExtensionPage>,
    _events: Subscription,
}

struct MonitorTab {
    view: Entity<ExtensionMonitor>,
    _events: Subscription,
}

/// What the buttons of the list and of a page ask for, by the key of the extension.
enum Action {
    Toggle(String),
    Reload(String),
    Uninstall(String),
    StopDeveloping(String),
    OpenFolder(String),
}

impl Workspace {
    /// The Extensions view of a window that has none yet.
    pub(super) fn new_extensions(window: &mut Window, cx: &mut Context<Self>) -> ExtensionsState {
        let panel = cx.new(|cx| ExtensionsPanel::new(window, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| {
            this.extensions_event(event, window, cx);
        });
        ExtensionsState {
            panel,
            pages: Vec::new(),
            monitor: None,
            surfaces: Vec::new(),
            outside: super::surface_watch::OutsideWatch::new(window, cx),
            web_events: Vec::new(),
            raw_problems: Vec::new(),
            problems: BTreeMap::new(),
            _events: events,
        }
    }

    /// Registers the Extensions commands on the workspace's root element.
    pub(super) fn extension_actions(root: Div, cx: &mut Context<Self>) -> Div {
        root.on_action(cx.listener(Self::show_extensions))
            .on_action(cx.listener(Self::show_running_extensions))
            .on_action(cx.listener(Self::install_extension_from_file))
            .on_action(cx.listener(Self::install_extension_from_folder))
            .on_action(cx.listener(Self::new_extension))
            .on_action(cx.listener(Self::develop_extension))
    }

    fn show_extensions(&mut self, _: &ShowExtensions, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar_view(SidebarView::Extensions, window, cx);
    }

    fn show_running_extensions(
        &mut self,
        _: &ShowRunningExtensions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_extension_monitor(window, cx);
    }

    /// Puts the cursor in the filter of the Extensions view.
    pub(super) fn focus_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.extensions_ui
            .panel
            .update(cx, |panel, cx| panel.show(window, cx));
    }

    /// The extensions changed, here or in another window: the list and the open pages show them
    /// as they are, and servers they contribute are started.
    pub(crate) fn extensions_changed(
        &mut self,
        changes: &extensions::Changes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for id in &changes.restarted {
            self.clear_extension_marks(id, cx);
            self.clear_extension_diagnostics(id, cx);
            self.extensions.drop_status_of(id);
        }
        // Every script started over: what the old ones put on screen goes with them.
        if changes.fresh {
            self.clear_all_extension_marks(cx);
            self.clear_all_extension_diagnostics(cx);
            self.extensions.drop_all_status();
        }
        if changes.fresh || !changes.restarted.is_empty() {
            self.forget_found_tasks();
            self.refresh_ext_features(window, cx);
        }
        if changes.languages {
            self.refresh_languages(window, cx);
        }
        if changes.builtin_languages {
            // A language that is off has no server, and one that is on again gets its own.
            self.lsp_restart(window, cx);
        }
        // Only the window the person is in says it: the notice is about the whole program.
        if let Some(fallback) = &changes.theme_fallback
            && window.is_window_active()
        {
            window.push_notification(
                Toast::info(format!(
                    "{} is not available any more, so {} is showing.",
                    fallback.from, fallback.to
                ))
                .fading(),
                cx,
            );
        }
        self.refresh_providers(cx);
        // Scripts that start now read which folders are open without waiting for an event.
        self.publish_to_extensions(cx);
        self.extension_views_changed(changes, window, cx);
        self.drop_stale_extension_state(cx);
        self.push_extension_settings(cx);
        if changes.settings {
            self.rebuild_settings(window, cx);
        }
        self.extensions_ui
            .panel
            .update(cx, ExtensionsPanel::changed);
        let found = extensions::problems(cx);
        if found != self.extensions_ui.raw_problems {
            self.extensions_ui.problems = super::extension_develop::problems_by_file(found.clone())
                .into_iter()
                .collect();
            let before = std::mem::replace(&mut self.extensions_ui.raw_problems, found);
            self.mark_extension_problems(&before, cx);
            self.schedule_problems_refresh(cx);
        }
        self.refresh_extension_pages(window, cx);
        if changes.servers {
            self.extension_servers_loaded(window, cx);
        } else if changes.debuggers {
            self.json_servers_stale(cx);
        }
        if changes.debuggers {
            self.reread_launch_files(cx);
        }
    }

    /// Shows every open page as its extension is now; a page whose extension is gone is closed.
    pub(super) fn refresh_extension_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pages: Vec<(Entity<ExtensionPage>, String)> = self
            .extensions_ui
            .pages
            .iter()
            .map(|tab| (tab.view.clone(), tab.view.read(cx).key().to_owned()))
            .collect();
        for (view, key) in pages {
            // A page of an extension a registry lists gives way to its page as installed.
            let installed = key
                .strip_prefix(extensions::gallery::PAGE_PREFIX)
                .and_then(|id| extensions::gallery::installed_key(id, cx));
            if let Some(installed) = installed {
                self.close_extension_page(view.entity_id(), window, cx);
                self.open_extension_page(&installed, window, cx);
                continue;
            }
            match extensions::any_page_data(&key, cx) {
                Some(data) => view.update(cx, |page, cx| page.set_data(data, cx)),
                None => self.close_extension_page(view.entity_id(), window, cx),
            }
        }
    }

    fn extensions_event(
        &mut self,
        event: &ExtensionsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ExtensionsEvent::Open(key) => self.open_extension_page(key, window, cx),
            ExtensionsEvent::Toggle(key) => {
                Self::extension_action(Action::Toggle(key.clone()), window, cx);
            }
            ExtensionsEvent::Reload(key) => {
                Self::extension_action(Action::Reload(key.clone()), window, cx);
            }
            ExtensionsEvent::Uninstall(key) => {
                Self::extension_action(Action::Uninstall(key.clone()), window, cx);
            }
            ExtensionsEvent::StopDeveloping(key) => {
                Self::extension_action(Action::StopDeveloping(key.clone()), window, cx);
            }
            ExtensionsEvent::OpenFolder(key) => {
                Self::extension_action(Action::OpenFolder(key.clone()), window, cx);
            }
            ExtensionsEvent::InstallFile => Self::choose_extension_to_install(true, window, cx),
            ExtensionsEvent::InstallPackage(path) => {
                Self::install_extension(path.clone(), window, cx);
            }
            ExtensionsEvent::InstallFolder => Self::choose_extension_to_install(false, window, cx),
            ExtensionsEvent::New => self.start_new_extension(window, cx),
            ExtensionsEvent::Develop => Self::choose_extension_to_develop(window, cx),
            ExtensionsEvent::ShowRunning => self.open_extension_monitor(window, cx),
            ExtensionsEvent::ReloadAll => Self::reload_all_extensions(window, cx),
            ExtensionsEvent::OpenExtensionsFolder => Self::show_extensions_folder(window, cx),
            ExtensionsEvent::BrowseOpened => {
                extensions::gallery::refresh(false, cx).detach();
            }
            ExtensionsEvent::OpenListed(id) => self.open_listed_page(id, window, cx),
            ExtensionsEvent::Install(id) => Self::install_listed(id, window, cx),
            ExtensionsEvent::Update(id) => Self::update_listed(id, window, cx),
            ExtensionsEvent::UpdateAll => Self::update_all(window, cx),
            ExtensionsEvent::CheckUpdates => Self::check_extension_updates(window, cx),
        }
    }

    fn page_event(&mut self, event: &PageEvent, window: &mut Window, cx: &mut Context<Self>) {
        let action = match event {
            PageEvent::Toggle(key) => Action::Toggle(key.clone()),
            PageEvent::Reload(key) => Action::Reload(key.clone()),
            PageEvent::Uninstall(key) => Action::Uninstall(key.clone()),
            PageEvent::StopDeveloping(key) => Action::StopDeveloping(key.clone()),
            PageEvent::OpenFolder(key) => Action::OpenFolder(key.clone()),
            PageEvent::OpenFile(path) => {
                self.open_path(path.clone(), window, cx);
                return;
            }
            PageEvent::Install(id) => {
                Self::install_listed(id, window, cx);
                return;
            }
            PageEvent::Update(id) => {
                Self::update_listed(id, window, cx);
                return;
            }
            PageEvent::Rollback(id) => {
                Self::confirm_rollback(id, window, cx);
                return;
            }
            PageEvent::ToggleAutoUpdate(id) => {
                Self::toggle_auto_update(id, cx);
                return;
            }
            PageEvent::Cancel(id) => {
                Self::cancel_install(id, cx);
                return;
            }
        };
        Self::extension_action(action, window, cx);
    }

    fn extension_action(action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Toggle(key) => {
                if let Some(item) = item_of(&key, cx) {
                    extensions::set_enabled(&key, !item.enabled, cx);
                }
            }
            Action::Reload(key) => {
                let name = item_of(&key, cx).map(|item| item.name);
                let reloaded = extensions::reload_extension(&key, cx);
                cx.spawn_in(window, async move |_, cx| {
                    reloaded.await;
                    if let Some(name) = name {
                        let _ = cx.update(|window, cx| {
                            window.push_notification(
                                Toast::info(format!("{name} reloaded.")).fading(),
                                cx,
                            );
                        });
                    }
                })
                .detach();
            }
            Action::Uninstall(key) => Self::confirm_uninstall(&key, window, cx),
            Action::StopDeveloping(key) => Self::stop_developing(&key, window, cx),
            Action::OpenFolder(key) => {
                if let Some(item) = item_of(&key, cx) {
                    cx.open_with_system(&item.dir);
                }
            }
        }
    }

    // --- Pages -----------------------------------------------------------

    /// Shows the page of the extension, opening it behind the other tabs of the focused group
    /// when it is not open.
    pub(super) fn open_extension_page(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .extensions_ui
            .pages
            .iter()
            .find(|tab| tab.view.read(cx).key() == key)
            .map(|tab| tab.view.entity_id());
        let id = if let Some(id) = existing {
            id
        } else {
            let Some(data) = extensions::any_page_data(key, cx) else {
                return;
            };
            let view = cx.new(|cx| ExtensionPage::new(data, cx));
            let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
                this.page_event(event, window, cx);
            });
            let id = view.entity_id();
            self.extensions_ui.pages.push(PageTab {
                view,
                _events: events,
            });
            self.area
                .groups
                .append(self.area.groups.focused(), TabKey::Extension(id));
            self.groups_changed(window, cx);
            id
        };
        self.show_extension_tab(id, window, cx);
    }

    /// Shows the page that lists what the running extensions do, opening it behind the other
    /// tabs of the focused group when it is not open. Looking at it is what takes away the
    /// warning in the status bar.
    pub(crate) fn open_extension_monitor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = if let Some(tab) = &self.extensions_ui.monitor {
            tab.view.entity_id()
        } else {
            let view = cx.new(ExtensionMonitor::new);
            let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| {
                this.monitor_event(event, window, cx);
            });
            let id = view.entity_id();
            self.extensions_ui.monitor = Some(MonitorTab {
                view,
                _events: events,
            });
            self.area
                .groups
                .append(self.area.groups.focused(), TabKey::Extension(id));
            self.groups_changed(window, cx);
            id
        };
        self.show_extension_tab(id, window, cx);
        extensions::acknowledge_slow(cx);
    }

    fn monitor_event(&mut self, event: &MonitorEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            MonitorEvent::Restart(key) => {
                Self::extension_action(Action::Reload(key.clone()), window, cx);
            }
            MonitorEvent::Toggle(key) => {
                Self::extension_action(Action::Toggle(key.clone()), window, cx);
            }
            MonitorEvent::OpenDetails(key) => self.open_extension_page(key, window, cx),
        }
    }

    /// The monitor page, when `key` is its tab.
    pub(crate) fn extension_monitor_for(&self, key: TabKey) -> Option<AnyElement> {
        let TabKey::Extension(id) = key else {
            return None;
        };
        let tab = self.extensions_ui.monitor.as_ref()?;
        (tab.view.entity_id() == id).then(|| tab.view.clone().into_any_element())
    }

    /// Brings the tab of an extension's page forward and gives it the keys.
    pub(super) fn show_extension_tab(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Extension(id);
        if let Some((group, index)) = self.area.groups.locate(&key) {
            if let Some(group) = self.area.groups.get_mut(group) {
                group.activate(index);
            }
            self.area.groups.focus(group);
        }
        self.reveal_editor_area(cx);
        self.sync_diff(window, cx);
        self.focus_active(window, cx);
        self.request_nav_sync(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// Closes the tab of an extension's page.
    pub(crate) fn close_extension_page(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.extensions_ui.pages.len();
        self.extensions_ui
            .pages
            .retain(|tab| tab.view.entity_id() != id);
        let monitor_closed = self
            .extensions_ui
            .monitor
            .as_ref()
            .is_some_and(|tab| tab.view.entity_id() == id);
        if monitor_closed {
            self.extensions_ui.monitor = None;
        }
        if self.extensions_ui.pages.len() != before || monitor_closed {
            self.remove_tab(TabKey::Extension(id));
            self.groups_changed(window, cx);
        }
    }

    /// Closes each of `keys` that is an extension page, as part of closing a group or all tabs.
    pub(super) fn close_extension_pages(
        &mut self,
        _: Batch,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            if let TabKey::Extension(id) = key {
                self.close_extension_page(*id, window, cx);
            }
        }
    }

    /// The page of the tab `key` names.
    pub(crate) fn extension_page_for(&self, key: TabKey) -> Option<&Entity<ExtensionPage>> {
        let TabKey::Extension(id) = key else {
            return None;
        };
        self.extensions_ui
            .pages
            .iter()
            .map(|tab| &tab.view)
            .find(|view| view.entity_id() == id)
    }

    /// The name and icon of the tab of an extension's page.
    pub(crate) fn extension_page_label(
        &self,
        key: TabKey,
        cx: &App,
    ) -> Option<(SharedString, IconName)> {
        let Some(view) = self.extension_page_for(key) else {
            return self
                .extension_monitor_for(key)
                .map(|_| ("Running Extensions".into(), IconName::Activity));
        };
        Some((view.read(cx).name().to_owned().into(), IconName::Blocks))
    }

    /// The tabs of the extension pages, in no order.
    pub(super) fn extension_page_keys(&self) -> Vec<TabKey> {
        self.extensions_ui
            .pages
            .iter()
            .map(|tab| tab.view.entity_id())
            .chain(
                self.extensions_ui
                    .monitor
                    .iter()
                    .map(|tab| tab.view.entity_id()),
            )
            .map(TabKey::Extension)
            .collect()
    }

    // --- Installing ------------------------------------------------------

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    fn install_extension_from_file(
        &mut self,
        _: &InstallExtensionFromFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::choose_extension_to_install(true, window, cx);
    }

    #[expect(clippy::unused_self, reason = "action handlers take the view")]
    fn install_extension_from_folder(
        &mut self,
        _: &InstallExtensionFromFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Self::choose_extension_to_install(false, window, cx);
    }

    /// Asks for a `.vireoext` file, or a folder, and installs the extension in it.
    fn choose_extension_to_install(file: bool, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: file,
            directories: !file,
            multiple: false,
            prompt: Some("Install".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(source) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |_, window, cx| {
                Self::install_extension(source, window, cx);
            });
        })
        .detach();
    }

    /// Unpacks and checks the extension at `source` away from the interface thread, then asks
    /// before installing one that wants permissions.
    pub(crate) fn install_extension(source: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = extensions::extensions_dir() else {
            alert(
                window,
                cx,
                "Cannot install here",
                "There is no configuration folder to install into.",
            );
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let prepared = cx
                .background_spawn(async move { prepare(&source, &dir) })
                .await;
            let _ = this.update_in(cx, |_, window, cx| match prepared {
                Ok(prepared) => Self::confirm_install(prepared, window, cx),
                Err(error) => Self::install_failed(&error, window, cx),
            });
        })
        .detach();
    }

    fn install_failed(error: &PackageError, window: &mut Window, cx: &mut App) {
        match error {
            PackageError::Invalid(findings) => {
                let shown = findings.iter().take(6).map(ToString::to_string);
                let more = findings.len().saturating_sub(6);
                let items: Vec<String> = shown
                    .chain((more > 0).then(|| format!("…and {more} more")))
                    .collect();
                confirm(
                    window,
                    cx,
                    Prompt::new("This is not a valid extension")
                        .kind(Kind::Danger)
                        .message("Fix these and install it again:")
                        .items(items)
                        .items_whole()
                        .primary("OK")
                        .without_cancel(),
                )
                .detach();
            }
            other => alert(
                window,
                cx,
                "The extension was not installed",
                &other.to_string(),
            ),
        }
    }

    /// Asks before installing an extension that asks for permissions, in plain words; installs
    /// at once one that asks for none.
    fn confirm_install(prepared: Prepared, window: &mut Window, cx: &mut Context<Self>) {
        let manifest = prepared.manifest();
        let permissions = details::permissions(manifest);
        if permissions.is_empty() {
            Self::commit_install(prepared, window, cx);
            return;
        }
        let updating = prepared.replaces().is_some();
        let prompt = Prompt::new(format!(
            "{} {} {}?",
            if updating { "Update" } else { "Install" },
            manifest.name,
            manifest.version
        ))
        .kind(Kind::Info)
        .message(format!("{} asks to be allowed to:", manifest.name))
        .items(permissions.into_iter().map(|(_, text)| text))
        .items_whole()
        .primary(if updating { "Update" } else { "Install" });
        let answer = confirm(window, cx, prompt);
        cx.spawn_in(window, async move |this, cx| {
            // Not accepting drops `prepared`, which removes what was unpacked.
            if answer.await.accepted() {
                let _ = this.update_in(cx, |_, window, cx| {
                    Self::commit_install(prepared, window, cx);
                });
            }
        })
        .detach();
    }

    fn commit_install(prepared: Prepared, window: &mut Window, cx: &mut Context<Self>) {
        let name = prepared.manifest().name.clone();
        let version = prepared.manifest().version.clone();
        let before = prepared.replaces().map(|old| old.manifest.version.clone());
        cx.spawn_in(window, async move |this, cx| {
            let committed = cx.background_spawn(async move { prepared.commit() }).await;
            let _ = this.update_in(cx, |this, window, cx| match committed {
                Ok(extension) => {
                    let key = extension.dir.display().to_string();
                    // What came from a file is not what a registry vouched for, whatever was
                    // installed under this id before.
                    extensions::gallery::forget(&extension.manifest.id, cx);
                    extensions::add(extension, Origin::Installed, cx);
                    let text = match before {
                        Some(before) if before != version => {
                            format!("Updated {name} from {before} to {version}.")
                        }
                        Some(_) => format!("Reinstalled {name} {version}."),
                        None => format!("Installed {name} {version}."),
                    };
                    let note = Toast::success(text).action(
                        "Show",
                        ButtonKind::Secondary,
                        move |window, cx| {
                            let key = key.clone();
                            if let Some(this) = crate::windows::last_used(cx) {
                                this.update(cx, |this, window, cx| {
                                    this.open_extension_page(&key, window, cx);
                                });
                            }
                            let _ = window;
                        },
                    );
                    window.push_notification(note.fading(), cx);
                    this.show_sidebar_view(SidebarView::Extensions, window, cx);
                }
                Err(error) => Self::install_failed(&error, window, cx),
            });
        })
        .detach();
    }

    // --- Removing --------------------------------------------------------

    fn confirm_uninstall(key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = item_of(key, cx) else {
            return;
        };
        let answer = confirm(
            window,
            cx,
            Prompt::new(format!("Uninstall {}?", item.name))
                .message("Its folder and what it stored are deleted. This cannot be undone.")
                .destructive()
                .primary("Uninstall"),
        );
        let key = key.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            if !answer.await.accepted() {
                return;
            }
            let Some(dir) = extensions::extensions_dir() else {
                return;
            };
            let folder = item.dir.clone();
            let removed = cx
                .background_spawn(async move { vireo_extensions::uninstall(&dir, &folder) })
                .await;
            let _ = this.update_in(cx, |_, window, cx| match removed {
                Ok(()) => {
                    extensions::remove(&key, cx);
                    extensions::forget_data(&item.id, cx);
                    extensions::gallery::forget(&item.id, cx);
                    window.push_notification(
                        Toast::info(format!("Uninstalled {}.", item.name)).fading(),
                        cx,
                    );
                }
                Err(error) => alert(
                    window,
                    cx,
                    "The extension was not removed",
                    &error.to_string(),
                ),
            });
        })
        .detach();
    }

    fn reload_all_extensions(window: &mut Window, cx: &mut Context<Self>) {
        let reloaded = extensions::reload(cx);
        cx.spawn_in(window, async move |_, cx| {
            reloaded.await;
            let _ = cx.update(|window, cx| {
                let count = extensions::items(cx).len();
                let text = match count {
                    1 => "1 extension loaded.".to_owned(),
                    count => format!("{count} extensions loaded."),
                };
                window.push_notification(Toast::info(text).fading(), cx);
            });
        })
        .detach();
    }

    fn show_extensions_folder(window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = extensions::extensions_dir() else {
            return;
        };
        if let Err(err) = std::fs::create_dir_all(&dir) {
            window.push_notification(Toast::error(err.to_string()), cx);
            return;
        }
        cx.open_with_system(&dir);
    }
}

fn item_of(key: &str, cx: &App) -> Option<Item> {
    extensions::all_items(cx)
        .into_iter()
        .find(|item| item.key == key)
}
