//! The pages of extensions: tabs of the editor area that an extension fills, with elements it
//! describes or with a web page of its own, and the documents of the file types it edits.
//!
//! A page is an [`ExtensionView`] shown as a tab. Each tab has a key, the id of the page and,
//! for a page that has one tab for each document or each name, the instance after a `#`; the
//! extension's updates and the person's events go by that key. A tab that edits a document
//! keeps the text the page last set and the text on disk, which tell whether it has unsaved
//! changes, and writes the file when asked to save.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vireo_extensions::{
    DocumentChange, DocumentSnapshot, Request, ViewEvent, ViewUpdate, WebSource,
};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::WindowExt as _;
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, IntoElement as _, SharedString,
    Subscription, Window,
};
use vireo_ui::toast::Toast;

use super::{TabKey, Workspace};
use crate::actions::OpenWith;
use crate::extension_views::{ExtensionView, Surface, ViewId};
use crate::extensions::{self, EditorDecl};
use crate::group::Batch;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::session::SurfaceSnapshot;
use crate::web_panel::{Source, WebPanel, WebPanelEvent};
use crate::workspace::Then;

/// The biggest file an extension's editor is given, in bytes.
const MAX_DOCUMENT: u64 = 8 * 1024 * 1024;

/// What a tab holds of the file it edits.
pub(in crate::workspace) struct SurfaceDocument {
    pub(in crate::workspace) path: PathBuf,
    /// What the page last set, which is what the file holds after a save.
    pub(in crate::workspace) text: Arc<str>,
    /// What the file held when it was read or written last.
    pub(in crate::workspace) saved: Arc<str>,
}

impl SurfaceDocument {
    fn snapshot(&self) -> DocumentSnapshot {
        DocumentSnapshot {
            path: self.path.display().to_string(),
            text: Arc::clone(&self.text),
            saved: Arc::clone(&self.saved),
        }
    }

    fn is_dirty(&self) -> bool {
        self.text != self.saved
    }
}

/// What a tab of a page shows.
pub(in crate::workspace) enum Body {
    /// Elements the extension describes.
    Tree(Entity<ExtensionView>),
    /// A web page of the extension's own.
    Web(Entity<WebPanel>),
}

impl Body {
    pub(in crate::workspace) fn entity_id(&self) -> EntityId {
        match self {
            Self::Tree(view) => view.entity_id(),
            Self::Web(panel) => panel.entity_id(),
        }
    }

    fn element(&self) -> AnyElement {
        match self {
            Self::Tree(view) => view.clone().into_any_element(),
            Self::Web(panel) => panel.clone().into_any_element(),
        }
    }

    fn focus_handle(&self, cx: &App) -> vireo_ui::gpui::FocusHandle {
        match self {
            Self::Tree(view) => vireo_ui::gpui::Focusable::focus_handle(view.read(cx), cx),
            Self::Web(panel) => vireo_ui::gpui::Focusable::focus_handle(panel.read(cx), cx),
        }
    }
}

/// An open tab of a page.
pub(in crate::workspace) struct SurfaceTab {
    /// The id of the page, and its instance after a `#`.
    pub(in crate::workspace) key: String,
    pub(in crate::workspace) extension: String,
    pub(in crate::workspace) page: String,
    pub(in crate::workspace) instance: Option<String>,
    pub(in crate::workspace) body: Body,
    pub(in crate::workspace) title: SharedString,
    pub(in crate::workspace) icon: IconName,
    pub(in crate::workspace) document: Option<SurfaceDocument>,
    _redraw: Subscription,
}

/// The id the pretend server of an extension's pages is named after.
fn web_host_key(extension: &str) -> String {
    extension.to_owned()
}

/// The key of the tab of `page` with `instance`.
pub(crate) fn surface_key(page: &str, instance: Option<&str>) -> String {
    match instance {
        Some(instance) => format!("{page}#{instance}"),
        None => page.to_owned(),
    }
}

/// The title a tab has when nobody gave it one: the last part of the id of the page.
fn plain_title(page: &str) -> String {
    page.rsplit('.').next().unwrap_or(page).replace('-', " ")
}

impl Workspace {
    fn surface_at(&self, key: &str) -> Option<usize> {
        self.extensions_ui
            .surfaces
            .iter()
            .position(|tab| tab.key == key)
    }

    fn surface_of(&self, id: EntityId) -> Option<&SurfaceTab> {
        self.extensions_ui
            .surfaces
            .iter()
            .find(|tab| tab.body.entity_id() == id)
    }

    /// The tab `key` names, if it is a page.
    pub(super) fn surface_for(&self, key: TabKey) -> Option<&SurfaceTab> {
        let TabKey::Page(id) = key else {
            return None;
        };
        self.surface_of(id)
    }

    /// The body of the tab `key`, when it is a page.
    pub(crate) fn surface_body(&self, key: TabKey) -> Option<AnyElement> {
        Some(self.surface_for(key)?.body.element())
    }

    /// What the tab `key` is called and its icon, when it is a page.
    pub(crate) fn surface_label(&self, key: TabKey) -> Option<(SharedString, IconName)> {
        let tab = self.surface_for(key)?;
        Some((tab.title.clone(), tab.icon))
    }

    /// What a tab that is not a file is called, and its icon.
    pub(crate) fn other_tab_label(
        &self,
        key: TabKey,
        cx: &App,
    ) -> Option<(SharedString, IconName)> {
        self.scratch_label(key, cx)
            .or_else(|| self.request_label(key, cx))
            .or_else(|| self.extension_page_label(key, cx))
            .or_else(|| self.surface_label(key))
    }

    /// Whether a tab that is not a file has changes that were not saved.
    pub(crate) fn other_tab_is_dirty(&self, key: TabKey, cx: &App) -> bool {
        self.request_is_dirty(key, cx) || self.surface_is_dirty(key)
    }

    /// Whether the tab `key` is a page whose document has changes that were not saved.
    pub(crate) fn surface_is_dirty(&self, key: TabKey) -> bool {
        self.surface_for(key)
            .and_then(|tab| tab.document.as_ref())
            .is_some_and(SurfaceDocument::is_dirty)
    }

    /// The tabs of pages, in no order.
    pub(super) fn surface_keys(&self) -> Vec<TabKey> {
        self.extensions_ui
            .surfaces
            .iter()
            .map(|tab| TabKey::Page(tab.body.entity_id()))
            .collect()
    }

    /// The tab of the page showing in the focused group.
    pub(super) fn active_surface_id(&self) -> Option<EntityId> {
        let key = *self.area.groups.focused_group().active_tab()?;
        Some(self.surface_for(key)?.body.entity_id())
    }

    /// What the tab `key` keeps for the next start.
    pub(super) fn surface_snapshot(&self, key: TabKey) -> Option<SurfaceSnapshot> {
        let tab = self.surface_for(key)?;
        Some(SurfaceSnapshot {
            extension: tab.extension.clone(),
            id: tab.page.clone(),
            instance: tab.instance.clone(),
            title: tab.title.to_string(),
            document: tab.document.is_some(),
        })
    }

    /// Opens a tab as an earlier run left it. The extension may not be loaded yet: the tab says
    /// so until it is, and is drawn then.
    pub(super) fn reopen_surface(
        &mut self,
        snapshot: &SurfaceSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let document = snapshot
            .document
            .then(|| snapshot.instance.as_deref().map(PathBuf::from))
            .flatten()
            .and_then(|path| {
                let text: Arc<str> = read_document(&path).ok()?.into();
                Some(SurfaceDocument {
                    path,
                    text: Arc::clone(&text),
                    saved: text,
                })
            });
        self.open_surface_unshown(
            &snapshot.extension,
            &snapshot.id,
            snapshot.instance.as_deref(),
            Some(snapshot.title.clone()),
            document,
            None,
            window,
            cx,
        )
    }

    /// Where the keys go when the tab showing is a page.
    pub(super) fn active_surface_focus(&self, cx: &App) -> Option<vireo_ui::gpui::FocusHandle> {
        let key = *self.area.groups.focused_group().active_tab()?;
        let tab = self.surface_for(key)?;
        Some(tab.body.focus_handle(cx))
    }

    /// Opens the page `page` as a tab, with the `instance` when it has one for each document or
    /// name, or brings its tab forward when it is open. The title and the icon default to the
    /// manifest's.
    #[allow(
        clippy::too_many_arguments,
        reason = "what a request of a script carries"
    )]
    pub(super) fn open_surface(
        &mut self,
        extension: &str,
        page: &str,
        instance: Option<&str>,
        title: Option<String>,
        icon: Option<&str>,
        document: Option<SurfaceDocument>,
        web: Option<WebSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let id =
            self.open_surface_unshown(extension, page, instance, title, document, web, window, cx);
        if let Some(tab) = self.surface_of_mut(id)
            && let Some(icon) = icon.and_then(vireo_ui::lucide)
        {
            tab.icon = icon;
        }
        self.show_surface_tab(id, window, cx);
        id
    }

    /// Makes the tab of a page and puts it last in the focused group, without showing it. A tab
    /// that is open is only found.
    #[allow(
        clippy::too_many_arguments,
        reason = "what a request of a script carries"
    )]
    fn open_surface_unshown(
        &mut self,
        extension: &str,
        page: &str,
        instance: Option<&str>,
        title: Option<String>,
        document: Option<SurfaceDocument>,
        web: Option<WebSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let key = surface_key(page, instance);
        if let Some(at) = self.surface_at(&key) {
            let tab = &mut self.extensions_ui.surfaces[at];
            if let Some(title) = title {
                tab.title = title.into();
            }
            return tab.body.entity_id();
        }
        let decl = extensions::page_decl(page, cx).cloned();
        let title = title
            .or_else(|| decl.as_ref().map(|decl| decl.title.clone()))
            .unwrap_or_else(|| plain_title(page));
        let icon = decl
            .and_then(|decl| decl.icon)
            .as_deref()
            .and_then(vireo_ui::lucide)
            .unwrap_or(IconName::Blocks);
        let project = self.active_project(cx).map(|project| project.root.clone());
        if let Some(document) = &document {
            extensions::set_document(&key, Some(document.snapshot()), cx);
        }
        let web = web.or_else(|| {
            let file = extensions::page_decl(page, cx)?.webview.clone()?;
            Some(WebSource::File(file))
        });
        let body = if let Some(source) = web {
            self.make_web_body(extension, &key, &source, window, cx)
        } else {
            let view = cx.new(|cx| {
                let mut view = ExtensionView::new(ViewId::new(&key), cx);
                view.set_surface(Surface::Page, extension.to_owned(), project);
                view
            });
            view.update(cx, ExtensionView::show);
            Body::Tree(view)
        };
        let id = body.entity_id();
        let redraw = match &body {
            Body::Tree(view) => cx.observe(view, |_, _, cx| cx.notify()),
            Body::Web(panel) => cx.observe(panel, |_, _, cx| cx.notify()),
        };
        self.extensions_ui.surfaces.push(SurfaceTab {
            key,
            extension: extension.to_owned(),
            page: page.to_owned(),
            instance: instance.map(str::to_owned),
            body,
            title: title.into(),
            icon,
            document,
            _redraw: redraw,
        });
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Page(id));
        self.groups_changed(window, cx);
        id
    }

    /// Brings the tab of a page forward and gives it the keys.
    pub(super) fn show_surface_tab(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = TabKey::Page(id);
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
        self.save_session(cx);
        cx.notify();
    }

    /// Closes the tab of a page.
    pub(crate) fn close_surface(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self
            .extensions_ui
            .surfaces
            .iter()
            .position(|tab| tab.body.entity_id() == id)
        else {
            return;
        };
        let tab = self.extensions_ui.surfaces.remove(at);
        if tab.document.is_some() {
            extensions::set_document(&tab.key, None, cx);
        }
        self.remove_tab(TabKey::Page(id));
        self.groups_changed(window, cx);
        self.save_session(cx);
    }

    /// Closes the tab of a page after asking what to do with changes that were not saved.
    pub(crate) fn close_surface_asking(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.dirty_of(&[], &[TabKey::Page(id)], cx);
        self.resolve_unsaved(
            items,
            window,
            cx,
            Box::new(move |this, window, cx| this.close_surface(id, window, cx)),
        );
    }

    /// Closes each of `keys` that is a page, as part of closing a group or all tabs.
    pub(super) fn close_surfaces(
        &mut self,
        _: Batch,
        keys: &[TabKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            if let TabKey::Page(id) = key {
                self.close_surface(*id, window, cx);
            }
        }
    }

    /// Takes in what an extension drew of a page.
    pub(super) fn apply_surface_update(&mut self, update: &ViewUpdate, cx: &mut Context<Self>) {
        if let Some(tab) = self
            .extensions_ui
            .surfaces
            .iter()
            .find(|tab| tab.key == update.view)
            && let Body::Tree(view) = &tab.body
        {
            view.update(cx, |view, cx| view.apply(update, cx));
        }
    }

    /// What the script asked about pages.
    pub(super) fn page_request(
        &mut self,
        request: Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match request {
            Request::OpenPage {
                extension,
                page,
                instance,
                title,
                icon,
                web,
            } => {
                self.open_surface(
                    &extension,
                    &page,
                    instance.as_deref(),
                    title,
                    icon.as_deref(),
                    None,
                    web,
                    window,
                    cx,
                );
            }
            Request::PageMeta {
                key, title, icon, ..
            } => {
                if let Some(at) = self.surface_at(&key) {
                    let tab = &mut self.extensions_ui.surfaces[at];
                    if let Some(title) = title {
                        tab.title = title.into();
                    }
                    if let Some(icon) = icon.as_deref().and_then(vireo_ui::lucide) {
                        tab.icon = icon;
                    }
                    cx.notify();
                }
            }
            Request::ClosePage { key, .. } => {
                if let Some(id) = self
                    .surface_at(&key)
                    .map(|at| self.extensions_ui.surfaces[at].body.entity_id())
                {
                    self.close_surface(id, window, cx);
                }
            }
            Request::Document { key, change, .. } => self.change_document(&key, change, window, cx),
            Request::WebviewPost { key, message, .. } => self.post_to_web(&key, &message, cx),
            _ => {}
        }
    }

    /// The web page of the tab `key`, if that is what it is.
    fn web_of(&self, key: &str) -> Option<Entity<WebPanel>> {
        match &self.extensions_ui.surfaces[self.surface_at(key)?].body {
            Body::Web(panel) => Some(panel.clone()),
            Body::Tree(_) => None,
        }
    }

    /// Hands a message of a script to the web page of the tab `key`.
    fn post_to_web(&mut self, key: &str, message: &serde_json::Value, cx: &mut Context<Self>) {
        if let Some(panel) = self.web_of(key) {
            let json = message.to_string();
            panel.update(cx, |panel, _| panel.post(json));
        }
    }

    /// Starts the web page of the tab `key` for the extension `extension`.
    fn make_web_body(
        &mut self,
        extension: &str,
        key: &str,
        source: &WebSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Body {
        let dir = extensions::extension_dir(extension, cx).unwrap_or_default();
        let network = extensions::permits(extension, vireo_extensions::Permission::Network, cx);
        let source = match source {
            WebSource::File(file) => Source::File(file.clone()),
            WebSource::Html(html) => Source::Html(html.as_str().into()),
        };
        let panel =
            cx.new(|cx| WebPanel::new(&web_host_key(extension), dir, &source, network, window, cx));
        let tab = key.to_owned();
        let events = cx.subscribe_in(
            &panel,
            window,
            move |this, panel, event: &WebPanelEvent, window, cx| match event {
                WebPanelEvent::Message(json) => {
                    if let Ok(message) = serde_json::from_str(json) {
                        extensions::web_message(&tab, message, cx);
                    }
                }
                WebPanelEvent::Close => this.close_surface(panel.entity_id(), window, cx),
            },
        );
        self.extensions_ui.web_events.push(events);
        // The page starts the extension and has it hear that it is shown.
        extensions::send_view_event(
            ViewId::new(key),
            Some(extension.to_owned()),
            ViewEvent::Show,
            cx,
        );
        Body::Web(panel)
    }

    /// Takes the web pages that are not in sight out of sight: those of tabs behind another, and
    /// all of them while something else fills the editor area.
    pub(super) fn hide_unseen_panels(&self, cx: &mut Context<Self>) {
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
        for tab in &self.extensions_ui.surfaces {
            if let Body::Web(panel) = &tab.body
                && !shown.contains(&TabKey::Page(tab.body.entity_id()))
            {
                panel.read(cx).webview().hide();
            }
        }
    }

    /// Tells the web pages which keys are Vireo's, after the key map changed.
    pub(super) fn refresh_panel_chords(&self, cx: &App) {
        for tab in &self.extensions_ui.surfaces {
            if let Body::Web(panel) = &tab.body {
                panel.read(cx).set_chords(cx);
            }
        }
    }

    /// Asks which editor to open the file of the active tab in: the text editor, or one an
    /// extension offers for its type.
    pub(super) fn open_with(&mut self, _: &OpenWith, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .active_editor()
            .and_then(|editor| editor.read(cx).path().map(Path::to_path_buf))
        else {
            window.push_notification(Toast::info("Open a file first."), cx);
            return;
        };
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return;
        };
        let editors: Vec<EditorDecl> = extensions::editors_for(&name, cx)
            .into_iter()
            .cloned()
            .collect();
        if editors.is_empty() {
            window.push_notification(
                Toast::info("No extension offers another editor for this type of file.")
                    .title("Open With"),
                cx,
            );
            return;
        }
        let mut items = vec![QuickItem {
            label: "Text Editor".into(),
            detail: "Vireo".into(),
            ..QuickItem::default()
        }];
        items.extend(editors.iter().map(|editor| QuickItem {
            label: editor.title.clone().into(),
            detail: editor.extension.clone().into(),
            ..QuickItem::default()
        }));
        let options = QuickInputOptions {
            placeholder: format!("Open {name} with").into(),
            items,
            ..QuickInputOptions::default()
        };
        self.show_quick_input_or(
            options,
            window,
            cx,
            move |this, _, chosen, _, window, cx| match chosen {
                Some(0) => this.open_path_as_text(path, window, cx),
                Some(at) => {
                    if let Some(editor) = editors.get(at - 1) {
                        this.open_in_extension_editor(path, editor, window, cx);
                    }
                }
                None => {}
            },
            |_, _, _| {},
        );
    }

    // ---- Documents ---------------------------------------------------------------------------

    /// Does what a page asked of the document it edits.
    fn change_document(
        &mut self,
        key: &str,
        change: DocumentChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.surface_at(key) else {
            return;
        };
        match change {
            DocumentChange::Set(text) => {
                if let Some(document) = &mut self.extensions_ui.surfaces[at].document {
                    document.text = text.into();
                    extensions::set_document(key, Some(document.snapshot()), cx);
                }
                cx.notify();
            }
            DocumentChange::Save => {
                let id = self.extensions_ui.surfaces[at].body.entity_id();
                self.save_surface_then(id, window, cx, Box::new(|_, _, _| {}));
            }
            DocumentChange::Revert => self.revert_surface(at, window, cx),
        }
    }

    /// Throws the changes of a page's document away and reads the file again.
    fn revert_surface(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.extensions_ui.surfaces[at];
        let (key, id) = (tab.key.clone(), tab.body.entity_id());
        let Some(path) = tab.document.as_ref().map(|document| document.path.clone()) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async move { read_document(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) => {
                    let text: Arc<str> = text.into();
                    if let Some(tab) = this.surface_of_mut(id)
                        && let Some(document) = &mut tab.document
                    {
                        document.text = Arc::clone(&text);
                        document.saved = text;
                        extensions::set_document(&key, Some(document.snapshot()), cx);
                    }
                    extensions::document_changed(&key, cx);
                    cx.notify();
                }
                Err(message) => window.push_notification(Toast::error(message), cx),
            });
        })
        .detach();
    }

    fn surface_of_mut(&mut self, id: EntityId) -> Option<&mut SurfaceTab> {
        self.extensions_ui
            .surfaces
            .iter_mut()
            .find(|tab| tab.body.entity_id() == id)
    }

    /// Writes the document of the tab `id`, then runs `then`; a failure says so and runs nothing.
    pub(super) fn save_surface_then(
        &mut self,
        id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: Then,
    ) {
        let Some(tab) = self.surface_of(id) else {
            return;
        };
        let Some(document) = &tab.document else {
            then(self, window, cx);
            return;
        };
        let (key, path, text) = (
            tab.key.clone(),
            document.path.clone(),
            Arc::clone(&document.text),
        );
        cx.spawn_in(window, async move |this, cx| {
            let written = {
                let (path, text) = (path.clone(), Arc::clone(&text));
                cx.background_executor()
                    .spawn(async move { std::fs::write(&path, text.as_bytes()) })
                    .await
            };
            let _ = this.update_in(cx, |this, window, cx| match written {
                Ok(()) => {
                    if let Some(tab) = this.surface_of_mut(id)
                        && let Some(document) = &mut tab.document
                    {
                        document.saved = text;
                        extensions::set_document(&key, Some(document.snapshot()), cx);
                    }
                    cx.notify();
                    then(this, window, cx);
                }
                Err(error) => {
                    let note = Toast::error(format!("{}: {error}", path.display()))
                        .title("The file could not be saved");
                    window.push_notification(note, cx);
                }
            });
        })
        .detach();
    }

    /// Saves the document of the page showing, if it has one. Whether there was one.
    pub(super) fn save_active_surface(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(key) = self.area.groups.focused_group().active_tab().copied() else {
            return false;
        };
        let Some(tab) = self.surface_for(key).filter(|tab| tab.document.is_some()) else {
            return false;
        };
        let id = tab.body.entity_id();
        self.save_surface_then(id, window, cx, Box::new(|_, _, _| {}));
        true
    }

    /// Opens the file `path` in the editor of an extension: the file is read, then shown in a
    /// tab of the editor's page whose instance is the path.
    pub(crate) fn open_in_extension_editor(
        &mut self,
        path: PathBuf,
        editor: &EditorDecl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (extension, page) = (editor.extension.clone(), editor.page.clone());
        let instance = path.display().to_string();
        let key = surface_key(&page, Some(&instance));
        if let Some(id) = self
            .surface_at(&key)
            .map(|at| self.extensions_ui.surfaces[at].body.entity_id())
        {
            self.show_surface_tab(id, window, cx);
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let reading = path.clone();
            let read = cx
                .background_executor()
                .spawn(async move { read_document(&reading) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match read {
                Ok(text) => {
                    let text: Arc<str> = text.into();
                    let title = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned());
                    let document = SurfaceDocument {
                        path,
                        text: Arc::clone(&text),
                        saved: text,
                    };
                    this.open_surface(
                        &extension,
                        &page,
                        Some(&instance),
                        title,
                        None,
                        Some(document),
                        None,
                        window,
                        cx,
                    );
                }
                Err(message) => window.push_notification(Toast::error(message), cx),
            });
        })
        .detach();
    }

    /// Opens `path` in the editor an extension declares for its type, when one is the default.
    /// Whether it did.
    pub(super) fn open_with_default_editor(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(name) = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
        else {
            return false;
        };
        let Some(editor) = extensions::editors_for(&name, cx)
            .into_iter()
            .find(|editor| editor.default)
            .cloned()
        else {
            return false;
        };
        self.open_in_extension_editor(path.to_path_buf(), &editor, window, cx);
        true
    }
}

/// The text of the file `path`, or what to tell the person when it cannot be given to a page.
fn read_document(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .len();
    if size > MAX_DOCUMENT {
        return Err(format!(
            "{} is too large to open in an extension's editor.",
            path.display()
        ));
    }
    std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_named_by_its_page_and_its_instance() {
        assert_eq!(surface_key("acme.board.main", None), "acme.board.main");
        assert_eq!(
            surface_key("acme.board.main", Some("C:/a.board.json")),
            "acme.board.main#C:/a.board.json"
        );
    }

    #[test]
    fn a_tab_without_a_title_is_called_after_its_page() {
        assert_eq!(plain_title("acme.pulse.release-notes"), "release notes");
        assert_eq!(plain_title("dashboard"), "dashboard");
    }

    #[test]
    fn a_document_is_dirty_when_its_text_is_not_what_was_saved() {
        let document = |text: &str, saved: &str| SurfaceDocument {
            path: PathBuf::from("a.json"),
            text: text.into(),
            saved: saved.into(),
        };
        assert!(!document("{}", "{}").is_dirty());
        assert!(document("{ }", "{}").is_dirty());
        assert_eq!(document("a", "b").snapshot().path, "a.json");
    }
}
