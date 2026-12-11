//! The pages of extensions: tabs of the editor area that an extension fills, with elements it
//! describes or with a web page of its own, and the documents of the file types it edits.
//!
//! A page is an [`ExtensionView`] shown as a tab. Each tab has a key, the id of the page and,
//! for a page that has one tab for each document or each name, the instance after a `#`; the
//! extension's updates and the person's events go by that key. A tab that edits a document
//! keeps the text the page last set and the text on disk, which tell whether it has unsaved
//! changes, and writes the file when asked to save.

use std::path::{Path, PathBuf};

use vireo_extensions::{Request, ViewEvent, ViewUpdate, WebSource};
use vireo_ui::gpui::assets::IconName;
use vireo_ui::gpui::component::{ActiveTheme as _, WindowExt as _, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Subscription, Window, div,
};
use vireo_ui::loading::{Spinner, after_delay};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::zoomed;

use super::surface_documents::SurfaceDocument;
use super::{TabKey, Workspace};
use crate::actions::{OpenWebPanelDevTools, OpenWith};
use crate::extension_views::{ExtensionView, Surface, ViewId};
use crate::extensions::{self, EditorDecl};
use crate::group::Batch;
use crate::quick_input::{QuickInputOptions, QuickItem};
use crate::session::SurfaceSnapshot;
use crate::web_panel::{Source, WebPanel, WebPanelEvent};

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

    /// Whether this is the web page of a tab.
    pub(in crate::workspace) fn is_web(&self) -> bool {
        matches!(self, Self::Web(_))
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

/// What a tab that is not drawn yet waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::workspace) enum Waiting {
    /// The file it edits, which is being read.
    Document,
    /// Its extension, to give it the web page it had: one a script wrote.
    Script,
}

/// What a tab is opened with, besides the page.
#[derive(Default)]
pub(in crate::workspace) struct Contents {
    pub(in crate::workspace) document: Option<SurfaceDocument>,
    pub(in crate::workspace) web: Option<WebSource>,
    /// The tab is there, but its page starts later.
    pub(in crate::workspace) waiting: Option<Waiting>,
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
    pub(in crate::workspace) waiting: Option<Waiting>,
    /// Keeps the window drawing again when the body changes.
    #[allow(dead_code, reason = "held for as long as the tab is")]
    redraw: Subscription,
}

/// What a tab shows while its page is not drawn yet: a quiet note with a spinner, which comes in
/// only if the wait lasts.
fn waiting_note(tab: &SurfaceTab, waiting: Waiting, cx: &App) -> AnyElement {
    let what = match waiting {
        Waiting::Script => format!(
            "Waiting for {}\u{2026}",
            extensions::extension_name_of(&tab.extension, cx)
        ),
        Waiting::Document => format!("Opening {}\u{2026}", tab.title),
    };
    let note = v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap(zoomed(10.0))
        .child(Spinner::new().size(18.0))
        .child(
            div()
                .text_size(zoomed(12.0))
                .text_color(cx.theme().muted_foreground)
                .child(what),
        );
    after_delay(note, "surface-waiting").into_any_element()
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
    pub(super) fn surface_at(&self, key: &str) -> Option<usize> {
        self.extensions_ui
            .surfaces
            .iter()
            .position(|tab| tab.key == key)
    }

    pub(super) fn surface_of(&self, id: EntityId) -> Option<&SurfaceTab> {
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

    /// The body of the tab `key`, when it is a page. A tab that is not drawn yet says what it
    /// waits for.
    pub(crate) fn surface_body(&self, key: TabKey, cx: &App) -> Option<AnyElement> {
        let tab = self.surface_for(key)?;
        Some(match tab.waiting {
            Some(waiting) => waiting_note(tab, waiting, cx),
            None => tab.body.element(),
        })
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
            document: tab.document.is_some() || tab.waiting == Some(Waiting::Document),
            web: tab.body.is_web() || tab.waiting == Some(Waiting::Script),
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
        let path = snapshot
            .document
            .then(|| snapshot.instance.as_deref().map(PathBuf::from))
            .flatten();
        // A page of web elements that a script wrote has nothing to show until it writes them
        // again; a file is read before its page starts, without stopping the window.
        let declared =
            extensions::page_decl(&snapshot.id, cx).is_some_and(|decl| decl.webview.is_some());
        let waiting = if path.is_some() {
            Some(Waiting::Document)
        } else {
            (snapshot.web && !declared).then_some(Waiting::Script)
        };
        let contents = Contents {
            waiting,
            ..Contents::default()
        };
        let id = self.open_surface_unshown(
            &snapshot.extension,
            &snapshot.id,
            snapshot.instance.as_deref(),
            Some(snapshot.title.clone()),
            contents,
            window,
            cx,
        );
        if let Some(path) = path {
            let fs = self.document_fs(&path);
            Self::restore_document(id, fs, path, window, cx);
        }
        id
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
        contents: Contents,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let restoring = self
            .surface_at(&surface_key(page, instance))
            .is_some_and(|at| self.extensions_ui.surfaces[at].waiting == Some(Waiting::Script));
        let id = self.open_surface_unshown(extension, page, instance, title, contents, window, cx);
        if let Some(tab) = self.surface_of_mut(id)
            && let Some(icon) = icon.and_then(vireo_ui::lucide)
        {
            tab.icon = icon;
        }
        if !restoring {
            self.show_surface_tab(id, window, cx);
        }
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
        contents: Contents,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let key = surface_key(page, instance);
        if let Some(at) = self.surface_at(&key) {
            let tab = &mut self.extensions_ui.surfaces[at];
            if let Some(title) = title {
                tab.title = title.into();
            }
            let (id, waiting) = (tab.body.entity_id(), tab.waiting);
            // A tab that waits for its script starts with what the script gives it. One that
            // reads its file starts when the file is read.
            if waiting == Some(Waiting::Script) {
                return self.start_surface(id, contents, window, cx);
            }
            return id;
        }
        let Contents {
            document,
            web,
            waiting,
        } = contents;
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
            self.watch_surface_file(&document.path);
        }
        let web = web.or_else(|| {
            let file = extensions::page_decl(page, cx)?.webview.clone()?;
            Some(WebSource::File(file))
        });
        let body = if let Some(source) = web.filter(|_| waiting.is_none()) {
            self.make_web_body(extension, &key, &source, window, cx)
        } else {
            let view = cx.new(|cx| {
                let mut view = ExtensionView::new(ViewId::new(&key), cx);
                view.set_surface(Surface::Page, extension.to_owned(), project);
                view
            });
            if waiting.is_none() {
                view.update(cx, ExtensionView::show);
            }
            Body::Tree(view)
        };
        let id = body.entity_id();
        let redraw = Self::redraw_with(&body, cx);
        self.extensions_ui.surfaces.push(SurfaceTab {
            key,
            extension: extension.to_owned(),
            page: page.to_owned(),
            instance: instance.map(str::to_owned),
            body,
            title: title.into(),
            icon,
            document,
            waiting,
            redraw,
        });
        self.area
            .groups
            .append(self.area.groups.focused(), TabKey::Page(id));
        self.groups_changed(window, cx);
        id
    }

    /// Has the window drawn again when the body of a tab changes.
    fn redraw_with(body: &Body, cx: &mut Context<Self>) -> Subscription {
        match body {
            Body::Tree(view) => cx.observe(view, |_, _, cx| cx.notify()),
            Body::Web(panel) => cx.observe(panel, |_, _, cx| cx.notify()),
        }
    }

    /// Starts the page of a tab that waited for its file or its script, with `contents`. The
    /// tab keeps its place; its id changes when a web page takes the place of the elements.
    pub(super) fn start_surface(
        &mut self,
        id: EntityId,
        contents: Contents,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EntityId {
        let Some(at) = self
            .extensions_ui
            .surfaces
            .iter()
            .position(|tab| tab.body.entity_id() == id)
        else {
            return id;
        };
        let Contents { document, web, .. } = contents;
        if let Some(document) = &document {
            self.watch_surface_file(&document.path);
        }
        let tab = &mut self.extensions_ui.surfaces[at];
        tab.waiting = None;
        let (key, extension, page) = (tab.key.clone(), tab.extension.clone(), tab.page.clone());
        if let Some(document) = document {
            extensions::set_document(&key, Some(document.snapshot()), cx);
            tab.document = Some(document);
        }
        let web = web.or_else(|| {
            let file = extensions::page_decl(&page, cx)?.webview.clone()?;
            Some(WebSource::File(file))
        });
        let Some(source) = web else {
            if let Body::Tree(view) = &tab.body {
                view.update(cx, ExtensionView::show);
            }
            cx.notify();
            return id;
        };
        let body = self.make_web_body(&extension, &key, &source, window, cx);
        let new = body.entity_id();
        let redraw = Self::redraw_with(&body, cx);
        let tab = &mut self.extensions_ui.surfaces[at];
        tab.body = body;
        tab.redraw = redraw;
        self.area
            .groups
            .replace(&TabKey::Page(id), TabKey::Page(new));
        self.groups_changed(window, cx);
        self.save_session(cx);
        new
    }

    /// Opens the developer tools of the web page showing. They are for the authors of
    /// extensions, so only the pages of an extension loaded from a folder under development
    /// have them.
    pub(super) fn open_web_panel_devtools(
        &mut self,
        _: &OpenWebPanelDevTools,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self
            .active_surface_id()
            .and_then(|id| self.surface_of(id))
            .map(|tab| (tab.extension.clone(), &tab.body));
        let message = match panel {
            Some((extension, Body::Web(panel))) if extensions::is_developing(&extension, cx) => {
                panel.read(cx).webview().open_devtools();
                return;
            }
            Some((_, Body::Web(_))) => {
                "Developer tools are for extensions under development. Load the extension with \
                 Extensions: Develop Extension from Folder."
            }
            _ => "Show a web page of an extension first.",
        };
        window.push_notification(Toast::info(message).title("Developer Tools"), cx);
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
        // A tab that never started has nothing for the script to hear of.
        if tab.waiting.is_none() {
            extensions::page_closed(&tab.key, cx);
        }
        if let Some(document) = &tab.document {
            extensions::set_document(&tab.key, None, cx);
            self.unwatch_surface_file(&document.path);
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
                // A page is opened for the extension it belongs to: its script could otherwise
                // name the page of another extension whose id it is a prefix of, and put its
                // own contents in that tab.
                let opens = extensions::owner_of_id(&page, cx) == Some(extension.as_str())
                    && self
                        .surface_at(&surface_key(&page, instance.as_deref()))
                        .is_none_or(|at| self.extensions_ui.surfaces[at].extension == extension);
                if !opens {
                    return;
                }
                self.open_surface(
                    &extension,
                    &page,
                    instance.as_deref(),
                    title,
                    icon.as_deref(),
                    Contents {
                        web,
                        ..Contents::default()
                    },
                    window,
                    cx,
                );
            }
            Request::PageMeta {
                extension,
                key,
                title,
                icon,
            } => {
                if let Some(at) = self.surface_of_extension(&key, &extension) {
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
            Request::ClosePage { extension, key } => {
                if let Some(id) = self
                    .surface_of_extension(&key, &extension)
                    .map(|at| self.extensions_ui.surfaces[at].body.entity_id())
                {
                    self.close_surface(id, window, cx);
                }
            }
            Request::Document {
                extension,
                key,
                change,
            } if self.surface_of_extension(&key, &extension).is_some() => {
                self.change_document(&key, change, window, cx);
            }
            Request::WebviewPost {
                extension,
                key,
                message,
            } if self.surface_of_extension(&key, &extension).is_some() => {
                self.post_to_web(&key, &message, cx);
            }
            _ => {}
        }
    }

    /// The index of the tab `key`, if it belongs to `extension`: what a script asks of a tab
    /// is for its own tabs only.
    fn surface_of_extension(&self, key: &str, extension: &str) -> Option<usize> {
        self.surface_at(key)
            .filter(|at| self.extensions_ui.surfaces[*at].extension == extension)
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
}
