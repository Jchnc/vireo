//! The request tabs of the window: opening them, the requests of `.http` files that are sent
//! from their lines, and saving a request in a collection.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use vireo_chirp::{Dynamic, Request, Variables, collection, curl, parse};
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
use crate::actions::{CopyRequestAsCurl, ImportRequestFromCurl, NewRequestTab, SendRequest};
use crate::chirp::{ChirpEvent, ChirpView, Hub, Origin};
use crate::group::Batch;
use crate::quick_input::{QuickInputOptions, QuickItem};

/// What the window keeps of its requests.
pub(super) struct RequestsState {
    pub(super) hub: Entity<Hub>,
    tabs: Vec<RequestTab>,
    /// How the last send of each request of each file went, which the buttons in the gutter
    /// show, by the key of the request.
    states: HashMap<PathBuf, HashMap<String, RunState>>,
}

/// An open request tab.
struct RequestTab {
    view: Entity<ChirpView>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub(super) fn new_requests(cx: &mut Context<Self>) -> RequestsState {
        RequestsState {
            hub: cx.new(|_| Hub::new()),
            tabs: Vec::new(),
            states: HashMap::new(),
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
        .on_action(cx.listener(Self::send_request_action))
        .on_action(cx.listener(Self::copy_request_as_curl))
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
    fn sync_requests_root(&self, cx: &mut Context<Self>) {
        let root = self.requests_root(cx);
        self.requests
            .hub
            .update(cx, |hub, cx| hub.set_root(root.as_deref(), cx));
    }

    // ---- The tabs ----------------------------------------------------------------------------

    /// Opens a request tab, with `request` in it when there is one, and shows it. Returns the
    /// tab's id.
    pub(crate) fn open_request(
        &mut self,
        request: Option<(Request, Option<Origin>, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let view = self.make_request_tab(request, window, cx);
        let id = view.entity_id();
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Request(id));
        self.show_request_tab(id, window, cx);
        self.groups_changed(window, cx);
        id
    }

    /// Makes a request tab and registers it, without putting it in a group.
    fn make_request_tab(
        &mut self,
        request: Option<(Request, Option<Origin>, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ChirpView> {
        self.sync_requests_root(cx);
        let hub = self.requests.hub.clone();
        let view = cx.new(|cx| ChirpView::new(hub, window, cx));
        if let Some((request, origin, title)) = request {
            view.update(cx, |view, cx| {
                view.load(&request, origin, title, window, cx);
            });
        }
        let events = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &ChirpEvent, window, cx| {
                this.request_event(view, event, window, cx);
            },
        );
        // The name of the tab follows the address.
        let redraw = cx.observe(&view, |_, _, cx| cx.notify());
        self.requests.tabs.push(RequestTab {
            view: view.clone(),
            _subscriptions: vec![events, redraw],
        });
        view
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
    fn active_request(&self) -> Option<Entity<ChirpView>> {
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

    /// Where the keys go when the tab showing is a request.
    pub(super) fn active_request_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.active_request().map(|view| view.focus_handle(cx))
    }

    // ---- What a tab asks ----------------------------------------------------------------------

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
            ChirpEvent::Save { request, from } => {
                self.save_request_flow(view, request.clone(), from.clone(), window, cx);
            }
            ChirpEvent::Open { path, line } => {
                self.open_file_at(path, u32::try_from(*line + 1).ok(), None, window, cx);
            }
        }
    }

    /// How the requests of the file at `path` went, as the editor keys its buttons.
    pub(super) fn http_states(&self, path: &Path) -> HashMap<String, RunState> {
        self.requests.states.get(path).cloned().unwrap_or_default()
    }

    // ---- Saving ------------------------------------------------------------------------------

    /// Saves `request` in a collection: where it was opened from, or where the user says.
    fn save_request_flow(
        &mut self,
        view: &Entity<ChirpView>,
        request: Request,
        from: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_requests_root(cx);
        let Some(root) = self.requests_root(cx) else {
            window.push_notification(
                Toast::info("Open a folder first: requests are saved in it, as .http files.")
                    .title("There is nowhere to save it"),
                cx,
            );
            return;
        };
        if let Some((collection, title)) = from.filter(|(_, title)| !title.is_empty()) {
            Self::write_request(view, &root, (collection, title), request, window, cx);
            return;
        }
        let names: Vec<String> = self
            .requests
            .hub
            .read(cx)
            .collections
            .iter()
            .map(|collection| collection.name.clone())
            .collect();
        let options = QuickInputOptions {
            title: Some("Save to which collection?".into()),
            placeholder: "A collection, or a name for a new one".into(),
            plain: true,
            items: names
                .iter()
                .map(|name| QuickItem {
                    icon: Some(IconName::FolderOpen),
                    label: name.clone().into(),
                    ..QuickItem::default()
                })
                .collect(),
            free_text: Some("New Collection".into()),
            ..QuickInputOptions::default()
        };
        let view = view.clone();
        self.show_quick_input(
            options,
            window,
            cx,
            move |this, text, item, _, window, cx| {
                let collection = match item.and_then(|index| names.get(index)) {
                    Some(name) => name.clone(),
                    None => text.trim().to_owned(),
                };
                if collection.is_empty() {
                    return;
                }
                let suggestion = request_title(&request);
                let options = QuickInputOptions {
                    title: Some(format!("Save to {collection} as").into()),
                    placeholder: "A name for the request".into(),
                    initial: suggestion,
                    plain: true,
                    free_text: Some("Save".into()),
                    ..QuickInputOptions::default()
                };
                this.show_quick_input(options, window, cx, move |this, title, _, _, window, cx| {
                    let Some(root) = this.requests_root(cx) else {
                        return;
                    };
                    if !title.trim().is_empty() {
                        Self::write_request(
                            &view,
                            &root,
                            (collection, title.trim().to_owned()),
                            request,
                            window,
                            cx,
                        );
                    }
                });
            },
        );
    }

    /// Writes `request` into `collection` of the folder `root`, as `title`, and tells `view`
    /// where it is saved.
    fn write_request(
        view: &Entity<ChirpView>,
        root: &Path,
        (collection, title): (String, String),
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = root.to_path_buf();
        let view = view.clone();
        let (name, heading) = (collection.clone(), title.clone());
        let writing = cx.background_spawn({
            let root = root.clone();
            async move { collection::save(&root, &collection, &title, &request) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let saved = writing.await;
            let _ = this.update_in(cx, |this, window, cx| match saved {
                Ok(path) => {
                    this.requests.hub.update(cx, Hub::reload);
                    view.update(cx, |view, cx| view.saved(name, heading, cx));
                    window.push_notification(Toast::file(&path).title("Request saved"), cx);
                }
                Err(error) => window.push_notification(
                    Toast::error(error.to_string()).title("The request was not saved"),
                    cx,
                ),
            });
        })
        .detach();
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
        let origin = Origin {
            file: file.clone(),
            key: entry.key(),
            name: entry.name.clone(),
            variables: document
                .variables_above(entry.line)
                .map(|variable| (variable.name.clone(), variable.value.clone()))
                .collect(),
        };
        let request = entry.request.clone();
        let title = Some(entry.label());
        self.sync_requests_root(cx);
        if action == RunAction::CopyCommand {
            let hub = self.requests.hub.read(cx);
            let environment = hub.environments.variables(hub.environment.as_deref());
            let mut all = Variables::default();
            all.extend(environment);
            all.extend(origin.variables.iter().cloned());
            let (filled, _) = vireo_chirp::fill(&request, &all, &mut Dynamic::new());
            cx.write_to_clipboard(ClipboardItem::new_string(curl::to_curl(&filled)));
            window.push_notification(
                Toast::success("The command is on the clipboard").title("Copied as cURL"),
                cx,
            );
            return;
        }
        // The environments that sit beside the file are the ones it is sent in.
        self.requests
            .hub
            .update(cx, |hub, cx| hub.look_beside(&file, cx));
        let view = if let Some(view) = self.request_tab_of(&file, cx) {
            view
        } else {
            let view = self.make_request_tab(None, window, cx);
            // The tab stands beside the file, which leaves it little room.
            view.update(cx, |view, _| view.hide_rail());
            view
        };
        view.update(cx, |view, cx| {
            view.load(&request, Some(origin), title, window, cx);
            view.send(window, cx);
        });
        self.show_request_beside(&view, window, cx);
    }

    /// The request tab that shows the requests of `file`, if one is open.
    fn request_tab_of(&self, file: &Path, cx: &App) -> Option<Entity<ChirpView>> {
        self.requests
            .tabs
            .iter()
            .find(|tab| tab.view.read(cx).origin_file() == Some(file))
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

/// A name to offer for a request that is saved: its method and the path of its address.
fn request_title(request: &Request) -> String {
    let url = request.url.trim();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.split_once('/').map_or("", |(_, path)| path);
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if path.is_empty() {
        format!(
            "{} {}",
            request.method,
            rest.split(['/', '?']).next().unwrap_or_default()
        )
    } else {
        format!("{} /{path}", request.method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_request_is_offered_a_name_made_of_its_method_and_path() {
        let mut request = Request::get("https://api.test/users/7?x=1");
        assert_eq!(request_title(&request), "GET /users/7");
        request.method = "POST".to_owned();
        request.url = "http://localhost:3000/".to_owned();
        assert_eq!(request_title(&request), "POST localhost:3000");
        request.url = "{{host}}/orders/".to_owned();
        assert_eq!(request_title(&request), "POST /orders");
    }
}
