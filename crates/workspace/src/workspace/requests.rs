//! The request tabs of the window: opening them, the requests of `.http` files that are sent
//! from their lines, what the Requests view of the sidebar asks, and keeping the tabs between
//! runs.

mod save;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_chirp::{Variables, curl, parse};
use vireo_editor_view::{EditorView, RunAction, RunState, Runnable};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, EntityId, FocusHandle,
    Focusable as _, IntoElement as _, SharedString, Subscription, Window,
};
use vireo_ui::toast::Toast;

use super::project::ProjectSource;
use super::{TabKey, Workspace};
use crate::actions::{
    CopyRequestAsCurl, ImportRequestFromCurl, KeepSelectionInKeychain, NewRequestTab, SendRequest,
    ShowRequests,
};
use crate::chirp::{
    ChirpEvent, ChirpView, Hub, HubEvent, Opened, Origin, PanelEvent, RequestsPanel, SavedAs,
    Snapshot, Split,
};
use crate::group::Batch;
use crate::view_state::RequestsLayout;

/// What the window keeps of its requests.
pub(super) struct RequestsState {
    pub(super) hub: Entity<Hub>,
    /// The Requests view of the sidebar.
    pub(super) panel: Entity<RequestsPanel>,
    tabs: Vec<RequestTab>,
    _hub_events: Subscription,
    /// How the last send of each request of each file went, which the buttons in the gutter
    /// show, by the key of the request.
    states: HashMap<PathBuf, HashMap<String, RunState>>,
    _events: Subscription,
}

/// An open request tab.
struct RequestTab {
    view: Entity<ChirpView>,
    _subscriptions: Vec<Subscription>,
}

/// How many variables the hint about secrets in the shared file names before it says how many
/// more there are.
const HINTED: usize = 3;

/// What is said when the shared file of environments holds secrets in plain text.
fn shared_secrets_message(names: &[String]) -> String {
    let shown = names
        .iter()
        .take(HINTED)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let more = names.len().saturating_sub(HINTED);
    let listed = if more > 0 {
        format!("{shown} and {more} more")
    } else {
        shown
    };
    format!(
        "{} holds secrets in plain text ({listed}). It is shared, so Vireo leaves it as it is: \
         move them to {} to keep them in your keychain.",
        vireo_chirp::env::PUBLIC_FILE,
        vireo_chirp::env::PRIVATE_FILE,
    )
}

/// The calm hint that goes with [`shared_secrets_message`].
fn shared_secrets_hint(names: &[String]) -> Toast {
    Toast::info(shared_secrets_message(names)).title("Secrets in a shared file")
}

impl Workspace {
    pub(super) fn new_requests(window: &mut Window, cx: &mut Context<Self>) -> RequestsState {
        let hub = cx.new(|cx| {
            let mut hub = Hub::new();
            hub.reveal_history(cx);
            hub
        });
        let hub_events = cx.subscribe_in(&hub, window, |_, _, event: &HubEvent, window, cx| {
            if let HubEvent::SharedSecrets(names) = event {
                window.push_notification(
                    shared_secrets_hint(names).replacing::<HubEvent>().fading(),
                    cx,
                );
            }
        });
        let panel = cx.new(|cx| RequestsPanel::new(hub.clone(), window, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event: &PanelEvent, window, cx| {
            this.requests_panel_event(event, window, cx);
        });
        RequestsState {
            hub,
            panel,
            tabs: Vec::new(),
            _hub_events: hub_events,
            states: HashMap::new(),
            _events: events,
        }
    }

    /// Registers the commands of requests on the workspace's root element.
    pub(super) fn request_actions(
        root: vireo_ui::gpui::Div,
        cx: &mut Context<Self>,
    ) -> vireo_ui::gpui::Div {
        use vireo_ui::gpui::InteractiveElement as _;
        root.on_action(cx.listener(|this, _: &NewRequestTab, window, cx| {
            this.open_request(None, window, cx);
        }))
        .on_action(cx.listener(|this, _: &ShowRequests, window, cx| {
            this.show_sidebar_view(super::sidebar::SidebarView::Requests, window, cx);
        }))
        .on_action(cx.listener(Self::send_request_action))
        .on_action(cx.listener(Self::copy_request_as_curl))
        .on_action(
            cx.listener(|this, _: &KeepSelectionInKeychain, window, cx| {
                if let Some(view) = this.active_request() {
                    view.update(cx, |view, cx| view.keep_selection(window, cx));
                }
            }),
        )
        .on_action(cx.listener(Self::import_request_from_curl))
    }

    /// The folder the window works in, when it is on this computer, which is where requests are
    /// saved.
    fn requests_root(&self, cx: &Context<Self>) -> Option<PathBuf> {
        self.active_project(cx)
            .filter(|project| matches!(project.source, ProjectSource::Local))
            .map(|project| project.root.clone())
    }

    /// Points the shared state at the folder the window works in now.
    pub(super) fn sync_requests_root(&self, cx: &mut Context<Self>) {
        let root = self.requests_root(cx);
        self.requests
            .hub
            .update(cx, |hub, cx| hub.set_root(root.as_deref(), cx));
    }

    /// Brings the shared state in line with the settings.
    pub(super) fn apply_requests_settings(&self, cx: &mut Context<Self>) {
        let options = self.window_settings.requests.options();
        self.requests.hub.update(cx, |hub, cx| {
            hub.options = options;
            cx.notify();
        });
    }

    /// How the request tabs are split now.
    pub(super) fn requests_layout(&self, cx: &App) -> RequestsLayout {
        let split = self.requests.hub.read(cx).split;
        RequestsLayout {
            share: split.share,
            side_by_side: split.side_by_side,
        }
    }

    /// Splits the request tabs as an earlier run left them.
    pub(super) fn restore_requests_layout(&self, layout: RequestsLayout, cx: &mut Context<Self>) {
        self.requests.hub.update(cx, |hub, cx| {
            hub.split = Split {
                share: layout.share,
                side_by_side: layout.side_by_side,
            }
            .sanitized();
            cx.notify();
        });
    }

    /// Tells the Requests view which request the tab that shows is, so that its row is marked.
    pub(super) fn sync_requests_shown(&self, cx: &mut Context<Self>) {
        let shown = self
            .active_request()
            .and_then(|view| view.read(cx).saved_as().cloned());
        self.requests
            .panel
            .update(cx, |panel, cx| panel.set_shown(shown, cx));
    }

    // ---- The tabs ----------------------------------------------------------------------------

    /// Opens a request tab, with what `opened` holds in it when there is any, and shows it. A
    /// request that is saved and already has a tab is shown in that tab. Returns the tab's id.
    pub(crate) fn open_request(
        &mut self,
        opened: Option<Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let existing = opened
            .as_ref()
            .and_then(|opened| opened.saved_as.as_ref())
            .and_then(|saved| self.request_tab_saved_as(saved, cx));
        let send = opened.as_ref().is_some_and(|opened| opened.send);
        if let Some(view) = existing {
            let id = view.entity_id();
            self.show_request_tab(id, window, cx);
            if send {
                view.update(cx, |view, cx| view.send(window, cx));
            }
            return id;
        }
        let view = self.make_request_tab(opened, window, cx);
        let id = view.entity_id();
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Request(id));
        self.show_request_tab(id, window, cx);
        self.groups_changed(window, cx);
        if send {
            view.update(cx, |view, cx| view.send(window, cx));
        }
        id
    }

    /// The tab whose request is the one saved as `saved`.
    fn request_tab_saved_as(&self, saved: &SavedAs, cx: &App) -> Option<Entity<ChirpView>> {
        self.requests
            .tabs
            .iter()
            .find(|tab| tab.view.read(cx).saved_as() == Some(saved))
            .map(|tab| tab.view.clone())
    }

    /// Makes a request tab and registers it, without putting it in a group.
    fn make_request_tab(
        &mut self,
        opened: Option<Opened>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChirpView> {
        self.sync_requests_root(cx);
        let hub = self.requests.hub.clone();
        let view = cx.new(|cx| ChirpView::new(hub, window, cx));
        if let Some(opened) = opened {
            if let Some(origin) = &opened.origin {
                let file = origin.file.clone();
                self.requests
                    .hub
                    .update(cx, |hub, cx| hub.look_beside(&file, cx));
            }
            view.update(cx, |view, cx| {
                view.load(&opened.request, opened.origin, opened.title, window, cx);
                if let Some(saved_as) = opened.saved_as {
                    view.saved(saved_as, cx);
                }
            });
        }
        self.watch_request_tab(&view, window, cx);
        view
    }

    /// Starts following what a tab asks, and keeps it in the window's list.
    fn watch_request_tab(
        &mut self,
        view: &Entity<ChirpView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = cx.subscribe_in(
            view,
            window,
            |this, view, event: &ChirpEvent, window, cx| {
                this.request_event(view, event, window, cx);
            },
        );
        // The name of the tab follows the address, and its dot what was changed.
        let redraw = cx.observe(view, |this, _, cx| {
            this.sync_requests_shown(cx);
            cx.notify();
        });
        self.requests.tabs.push(RequestTab {
            view: view.clone(),
            _subscriptions: vec![events, redraw],
        });
    }

    /// Shows the tab of the request `view` in the group beside the focused one, without taking
    /// the keys from where they are: what a request sent from a file does, so that the file
    /// stays in front of the user.
    fn show_request_beside(
        &mut self,
        view: &Entity<ChirpView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Request(view.entity_id());
        if self.area.groups.locate(&key).is_none() {
            let beside = self.group_beside();
            self.area.groups.append(beside, key);
        }
        if let Some((group, index)) = self.area.groups.locate(&key)
            && let Some(group) = self.area.groups.get_mut(group)
        {
            group.activate(index);
        }
        self.reveal_editor_area(cx);
        self.sync_window_title(window, cx);
        cx.notify();
    }

    /// The tab of the request `key` names.
    pub(crate) fn request_for(&self, key: TabKey) -> Option<&Entity<ChirpView>> {
        let TabKey::Request(id) = key else {
            return None;
        };
        self.requests
            .tabs
            .iter()
            .map(|tab| &tab.view)
            .find(|view| view.entity_id() == id)
    }

    /// The request tab showing in the focused group.
    pub(super) fn active_request(&self) -> Option<Entity<ChirpView>> {
        self.request_for(*self.area.groups.focused_group().active_tab()?)
            .cloned()
    }

    /// The tabs of the requests, in no order.
    pub(super) fn request_tab_keys(&self) -> Vec<TabKey> {
        self.requests
            .tabs
            .iter()
            .map(|tab| TabKey::Request(tab.view.entity_id()))
            .collect()
    }

    /// Brings the tab of a request forward and gives it the keys.
    pub(super) fn show_request_tab(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Request(id);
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

    /// Closes the tab of a request; one that is on its way is stopped.
    pub(crate) fn close_request(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .requests
            .tabs
            .iter()
            .position(|tab| tab.view.entity_id() == id)
        else {
            return;
        };
        let tab = self.requests.tabs.remove(at);
        tab.view.update(cx, ChirpView::cancel);
        self.remove_tab(TabKey::Request(id));
        self.groups_changed(window, cx);
    }

    /// Closes the tab of a request, after asking what to do with changes that were not saved.
    pub(crate) fn close_request_asking(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Request(id);
        let items = self.dirty_of(&[], &[key], cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| this.close_request(id, window, cx)),
        );
    }

    /// Closes each of `keys` that is a request tab, as part of closing a group or all the tabs.
    pub(super) fn close_request_tabs(
        &mut self,
        _: Batch,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            if let TabKey::Request(id) = key {
                self.close_request(*id, window, cx);
            }
        }
    }

    /// The body of the tab `key`, when it is a request.
    pub(super) fn request_body(&self, key: TabKey) -> Option<AnyElement> {
        self.request_for(key)
            .map(|view| view.clone().into_any_element())
    }

    /// What the tab `key` is called and its icon, when it is a request.
    pub(crate) fn request_label(&self, key: TabKey, cx: &App) -> Option<(SharedString, IconName)> {
        let view = self.request_for(key)?;
        let view = view.read(cx);
        Some((view.name(cx).into(), IconName::SendHorizontal))
    }

    /// Whether the tab `key` is a request that changed since it was saved.
    pub(crate) fn request_is_dirty(&self, key: TabKey, cx: &App) -> bool {
        self.request_for(key)
            .is_some_and(|view| view.read(cx).is_dirty(cx))
    }

    /// Where the keys go when the tab showing is a request.
    pub(super) fn active_request_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.active_request().map(|view| view.focus_handle(cx))
    }

    // ---- Keeping the tabs between runs --------------------------------------------------------

    /// What the request tab `key` keeps for the next start.
    pub(super) fn request_snapshot(&self, key: TabKey, cx: &App) -> Option<Snapshot> {
        Some(self.request_for(key)?.read(cx).snapshot(cx))
    }

    /// Opens a request tab as an earlier run left it, in the group `group` at `index`.
    pub(super) fn reopen_request(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        // A request saved in a file is sent with the file's variables and the environments
        // beside it, as when it is opened from the file.
        let origin = snapshot.saved_as.as_ref().and_then(Origin::of_saved);
        if let Some(origin) = &origin {
            let file = origin.file.clone();
            self.sync_requests_root(cx);
            self.requests
                .hub
                .update(cx, |hub, cx| hub.look_beside(&file, cx));
        }
        let view = self.make_request_tab(None, window, cx);
        view.update(cx, |view, cx| view.restore(snapshot, origin, window, cx));
        let id = view.entity_id();
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Request(id));
        id
    }

    // ---- What a tab and the Requests view ask --------------------------------------------------

    fn request_event(
        &mut self,
        view: &Entity<ChirpView>,
        event: &ChirpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ChirpEvent::Ran { file, key, state } => {
                let states = self.requests.states.entry(file.clone()).or_default();
                match state {
                    Some(state) => {
                        states.insert(key.clone(), *state);
                    }
                    None => {
                        states.remove(key);
                    }
                }
                self.sync_run_states(cx);
            }
            ChirpEvent::Save {
                request,
                saved_as,
                ask,
            } => {
                self.request_save(view, request.clone(), saved_as.clone(), *ask, window, cx);
            }
            ChirpEvent::Open { path, line } => {
                self.open_file_at(path, u32::try_from(*line + 1).ok(), None, window, cx);
            }
            ChirpEvent::Preview { path } => {
                if let Some(url) = vireo_webview::address::file_url(path) {
                    self.open_browser(Some(url.to_string()), window, cx);
                }
            }
        }
    }

    fn requests_panel_event(
        &mut self,
        event: &PanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PanelEvent::Open(opened) => {
                self.open_request(Some(opened.clone()), window, cx);
            }
            PanelEvent::OpenFile { path, line } => {
                self.open_file_at(path, u32::try_from(*line + 1).ok(), None, window, cx);
            }
            PanelEvent::New => {
                self.open_request(None, window, cx);
            }
            PanelEvent::Ask(ask) => self.request_ask(ask.clone(), window, cx),
        }
    }

    /// How the requests of the file at `path` went, as the editor keys its buttons.
    pub(super) fn http_states(&self, path: &Path) -> HashMap<String, RunState> {
        self.requests.states.get(path).cloned().unwrap_or_default()
    }

    // ---- The requests of .http files ---------------------------------------------------------------

    /// A button in the gutter of a `.http` file, or its menu, was used.
    pub(super) fn http_run_requested(
        &mut self,
        editor: &Entity<EditorView>,
        runnable: &Runnable,
        action: RunAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = runnable.key();
        self.http_request(editor, Which::Key(&key, runnable.line), action, window, cx);
    }

    /// Sends the request the cursor is in, from the keyboard.
    fn send_request_action(
        &mut self,
        _: &SendRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.active_request() {
            view.update(cx, |view, cx| view.send(window, cx));
            return;
        }
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let line = editor.read(cx).editor().cursor_point().row;
        self.http_request(&editor, Which::Line(line), RunAction::Run, window, cx);
    }

    /// Puts the request the cursor is in on the clipboard as a cURL command; in a request tab,
    /// that tab's request.
    fn copy_request_as_curl(
        &mut self,
        _: &CopyRequestAsCurl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self.active_request() {
            view.update(cx, |view, cx| view.copy_curl(window, cx));
            return;
        }
        let Some(editor) = self.active_editor().cloned() else {
            return;
        };
        let line = editor.read(cx).editor().cursor_point().row;
        self.http_request(
            &editor,
            Which::Line(line),
            RunAction::CopyCommand,
            window,
            cx,
        );
    }

    /// Reads the cURL command on the clipboard into a request tab.
    fn import_request_from_curl(
        &mut self,
        _: &ImportRequestFromCurl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = if let Some(view) = self.active_request() {
            view
        } else {
            let id = self.open_request(None, window, cx);
            let Some(view) = self.request_for(TabKey::Request(id)).cloned() else {
                return;
            };
            view
        };
        view.update(cx, |view, cx| view.paste_curl(window, cx));
    }

    /// Finds the request of `editor`'s file that `which` names, and sends it or copies it as a
    /// command.
    fn http_request(
        &mut self,
        editor: &Entity<EditorView>,
        which: Which<'_>,
        action: RunAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = editor.read(cx);
        if view.language().map(|language| language.name()) != Some("HTTP") {
            window.push_notification(
                Toast::info("Put the cursor in a request of a .http file.")
                    .title("There is no request here"),
                cx,
            );
            return;
        }
        let Some(file) = view.path().map(Path::to_path_buf) else {
            window.push_notification(Toast::info("Save the file to send what is in it."), cx);
            return;
        };
        let text = view.editor().buffer().rope().to_string();
        let document = parse(&text);
        let entry = match which {
            Which::Key(key, line) => document
                .entries
                .iter()
                .find(|entry| entry.key() == key)
                .or_else(|| document.entries.iter().find(|entry| entry.line == line)),
            Which::Line(line) => document.entry_at(line),
        };
        let Some(entry) = entry else {
            window.push_notification(
                Toast::info("Put the cursor in a request of a .http file.")
                    .title("There is no request here"),
                cx,
            );
            return;
        };
        let origin = Origin::of(file.clone(), &document, entry);
        let request = entry.request.clone();
        let title = Some(entry.label());
        let saved_as = SavedAs {
            path: file.clone(),
            title: entry.title.clone(),
            line: entry.line,
        };
        self.sync_requests_root(cx);
        // The environments that sit beside the file are the ones it is sent in, and the ones its
        // command is written with.
        self.requests
            .hub
            .update(cx, |hub, cx| hub.look_beside(&file, cx));
        if action == RunAction::CopyCommand {
            let hub = self.requests.hub.read(cx);
            let environment = hub.environments.variables(hub.environment.as_deref());
            let mut all = Variables::default();
            all.extend(environment);
            all.extend(origin.variables.iter().cloned());
            let (filled, _) = vireo_chirp::fill(
                &request,
                &all,
                &mut crate::chirp::dynamic_for(Some(&file), cx),
            );
            cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(&filled)));
            window.push_notification(
                Toast::success("The command is on the clipboard").title("Copied as cURL"),
                cx,
            );
            return;
        }
        let view = if let Some(view) = self.request_tab_of(&file, cx) {
            view
        } else {
            self.make_request_tab(None, window, cx)
        };
        view.update(cx, |view, cx| {
            view.load(&request, Some(origin), title, window, cx);
            view.saved(saved_as, cx);
            view.send(window, cx);
        });
        self.show_request_beside(&view, window, cx);
    }

    /// The request tab that shows the requests of `file`, if one is open and holds no changes
    /// that sending another request would lose.
    fn request_tab_of(&self, file: &Path, cx: &App) -> Option<Entity<ChirpView>> {
        self.requests
            .tabs
            .iter()
            .find(|tab| {
                let view = tab.view.read(cx);
                view.origin_file() == Some(file) && !view.is_dirty(cx)
            })
            .map(|tab| tab.view.clone())
    }
}

/// Which request of a file.
#[derive(Clone, Copy)]
enum Which<'a> {
    /// The one the button of a line names: its key, and the line it had when it was found.
    Key(&'a str, usize),
    /// The one that holds a line.
    Line(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_names_a_few_variables_and_the_file_to_move_them_to() {
        let names = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let few = shared_secrets_message(&names(&["dev.token", "dev.api_key"]));
        assert!(few.contains("(dev.token, dev.api_key)"), "{few}");
        assert!(few.contains("http-client.env.json"), "{few}");
        assert!(few.contains("http-client.private.env.json"), "{few}");
        let many = shared_secrets_message(&names(&["a", "b", "c", "d", "e"]));
        assert!(many.contains("(a, b, c and 2 more)"), "{many}");
    }
}
