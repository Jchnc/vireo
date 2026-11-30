//! The left sidebar: the file tree and project search, one at a time.

use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _, Pixels, SharedString,
    Styled, Subscription, Window, div, px,
};

use vireo_ui::gpui::assets::IconName;
use vireo_ui::sidebar::{EmptyState, LinkButton};
use vireo_ui::{Edge, Press, ResizeHandle};

use std::collections::HashMap;
use std::path::Path;

use super::Workspace;
use crate::actions::{
    CollapseAllFolders, OpenFolder, RefreshExplorer, RevealActiveFile, ShowExplorer, ShowReplace,
    ShowSearch, ShowSourceControl, ToggleSidebar,
};
use crate::bookmarks_panel;
use crate::chirp;
use crate::extension_views::{ExtensionView, ViewId};
use crate::extensions;
use crate::project_panel::{self, ProjectPanel};
use crate::scm_panel::{self, ScmEvent, ScmPanel};
use crate::scratchpad::{self, Library};
use crate::search_panel::{self, SearchPanel};
use crate::testing_panel;
use crate::view_state::{SIDEBAR_WIDTH, SIDEBAR_WIDTH_DEFAULT, SidebarPane};
use crate::{local_history, settings};
use vireo_ui::zoom::{self, zoomed};

mod header;
pub(super) mod rail;
mod switch;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SidebarView {
    Explorer,
    Search,
    SourceControl,
    Testing,
    Debug,
    Bookmarks,
    Scratchpad,
    Requests,
    Remote,
    /// A view an extension contributes.
    ExtensionView(ViewId),
    Extensions,
}

impl From<SidebarView> for SidebarPane {
    fn from(view: SidebarView) -> Self {
        match view {
            SidebarView::Explorer => Self::Explorer,
            SidebarView::Search => Self::Search,
            SidebarView::SourceControl => Self::SourceControl,
            SidebarView::Testing => Self::Testing,
            SidebarView::Debug => Self::Debug,
            SidebarView::Bookmarks => Self::Bookmarks,
            SidebarView::Scratchpad => Self::Scratchpad,
            SidebarView::Requests => Self::Requests,
            SidebarView::Remote => Self::Remote,
            SidebarView::ExtensionView(id) => Self::ExtensionView(id),
            SidebarView::Extensions => Self::Extensions,
        }
    }
}

impl From<SidebarPane> for SidebarView {
    fn from(pane: SidebarPane) -> Self {
        match pane {
            SidebarPane::Explorer => Self::Explorer,
            SidebarPane::Search => Self::Search,
            SidebarPane::SourceControl => Self::SourceControl,
            SidebarPane::Testing => Self::Testing,
            SidebarPane::Debug => Self::Debug,
            SidebarPane::Bookmarks => Self::Bookmarks,
            SidebarPane::Scratchpad => Self::Scratchpad,
            SidebarPane::Requests => Self::Requests,
            SidebarPane::Remote => Self::Remote,
            SidebarPane::ExtensionView(id) => Self::ExtensionView(id),
            SidebarPane::Extensions => Self::Extensions,
        }
    }
}

/// The Source Control panel of one folder.
pub(super) struct ScmSection {
    pub(super) panel: Entity<ScmPanel>,
    _events: Subscription,
}

/// The room the editor area keeps beside the sidebar, at a zoom of one: enough for the tabs, the
/// toolbar and the welcome page to stay usable.
const EDITOR_AREA_MIN: f32 = 320.0;

/// How narrow a window can squeeze the sidebar, at a zoom of one, when it has no room for the
/// editor area to keep [`EDITOR_AREA_MIN`] beside even the narrowest sidebar the user can choose.
/// Its views drop what is secondary from their rows as it narrows.
const SIDEBAR_WIDTH_SQUEEZED: f32 = 120.0;

/// The widest the sidebar can be in a window `window` wide, with a rail `rail` wide, all at a zoom
/// of one: what leaves the editor area its minimum, and no less than the squeezed width.
fn sidebar_room(window: f32, rail: f32) -> f32 {
    (window - rail - EDITOR_AREA_MIN).max(SIDEBAR_WIDTH_SQUEEZED)
}

/// The width the sidebar is drawn at when the user chose `chosen`, in a window `window` wide with a
/// rail `rail` wide, all at a zoom of one. The choice is never changed by the window: it comes
/// back when the window grows.
fn fit_sidebar(chosen: f32, window: f32, rail: f32) -> f32 {
    chosen.min(sidebar_room(window, rail))
}

pub(super) struct Sidebar {
    pub(super) visible: bool,
    pub(super) view: SidebarView,
    pub(super) width: Pixels,
    pub(super) resizing: bool,
    /// Tracks whether the focus is anywhere inside the sidebar.
    pub(super) focus: FocusHandle,
    /// The views extensions contribute that this window has shown.
    pub(super) extension_views: HashMap<ViewId, Entity<ExtensionView>>,
}

impl Sidebar {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            visible: false,
            view: SidebarView::Explorer,
            width: px(SIDEBAR_WIDTH_DEFAULT),
            resizing: false,
            focus: cx.focus_handle(),
            extension_views: HashMap::new(),
        }
    }
}

impl Workspace {
    /// The width the sidebar is drawn at in `window`, at a zoom of one: the width the user chose,
    /// or less when the window leaves the editor area too little room. Every part of the window
    /// that depends on the sidebar's width asks here.
    pub(super) fn sidebar_width(&self, window: &Window, cx: &App) -> Pixels {
        let width = zoom::unscale(window.viewport_size().width.as_f32());
        px(fit_sidebar(
            self.sidebar.width.as_f32(),
            width,
            rail::width(cx),
        ))
    }

    pub(super) fn toggle_sidebar(
        &mut self,
        _: &ToggleSidebar,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.visible = !self.sidebar.visible;
        if !self.sidebar.visible {
            self.focus_active(window, cx);
        }
        cx.notify();
    }

    pub(super) fn show_explorer(
        &mut self,
        _: &ShowExplorer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_view(SidebarView::Explorer, window, cx);
    }

    /// Shows the explorer and runs `run` on the tree of the folder commands
    /// are for, when a folder is open.
    fn with_explorer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut ProjectPanel, &mut Context<ProjectPanel>),
    ) {
        let Some(project) = self.active_project(cx) else {
            return;
        };
        let panel = project.panel.clone();
        self.show_view(SidebarView::Explorer, window, cx);
        panel.update(cx, run);
    }

    pub(super) fn collapse_all_folders(
        &mut self,
        _: &CollapseAllFolders,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_explorer(window, cx, ProjectPanel::collapse_all);
    }

    pub(super) fn refresh_explorer(
        &mut self,
        _: &RefreshExplorer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_explorer(window, cx, ProjectPanel::refresh);
    }

    pub(super) fn reveal_active_file(
        &mut self,
        _: &RevealActiveFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.with_explorer(window, cx, ProjectPanel::reveal_active_file);
    }

    pub(super) fn show_search(
        &mut self,
        _: &ShowSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_view(SidebarView::Search, window, cx);
    }

    pub(super) fn show_replace(
        &mut self,
        _: &ShowReplace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_panel.update(cx, SearchPanel::reveal_replace);
        self.show_view(SidebarView::Search, window, cx);
    }

    pub(super) fn show_source_control(
        &mut self,
        _: &ShowSourceControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_view(SidebarView::SourceControl, window, cx);
    }

    /// Shows the Test Explorer, which lists the tests when it first shows.
    pub(super) fn show_testing_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(SidebarView::Testing, window, cx);
    }

    /// Shows `view` in the sidebar and moves the focus into it.
    pub(super) fn show_sidebar_view(
        &mut self,
        view: SidebarView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_view(view, window, cx);
    }

    /// The press of a view's icon: it shows the view, or, when that is the
    /// view the sidebar already shows, closes the sidebar.
    fn press_view(&mut self, view: SidebarView, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.visible && self.sidebar.view == view {
            self.toggle_sidebar(&ToggleSidebar, window, cx);
        } else {
            self.show_view(view, window, cx);
        }
    }

    fn show_view(&mut self, view: SidebarView, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.visible = true;
        self.sidebar.view = view;
        if let SidebarView::ExtensionView(id) = view {
            self.ensure_extension_view(id, cx);
        }
        self.focus_sidebar(window, cx);
        cx.notify();
    }

    pub(super) fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sidebar.view {
            SidebarView::Explorer => {
                if let Some(project) = self.active_project(cx) {
                    let handle = project.panel.focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }
            SidebarView::Search => self.focus_search(window, cx),
            SidebarView::SourceControl => {
                if let Some(project) = self.active_project(cx) {
                    let panel = project.scm.panel.clone();
                    window.focus(&panel.focus_handle(cx), cx);
                    panel.update(cx, ScmPanel::refresh);
                }
            }
            SidebarView::Testing => {
                if let Some(project) = self.active_project(cx) {
                    let handle = project.tests.panel.focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }
            SidebarView::Debug => {
                let handle = self.debug.panel.focus_handle(cx);
                window.focus(&handle, cx);
            }
            SidebarView::Bookmarks => {
                let handle = self.bookmarks.panel.focus_handle(cx);
                window.focus(&handle, cx);
            }
            SidebarView::Requests => {
                // Showing it reads the folder again, for files may have changed.
                self.sync_requests_root(cx);
                self.requests.hub.update(cx, chirp::Hub::reload);
                self.requests
                    .panel
                    .update(cx, |panel, cx| panel.focus_search(window, cx));
            }
            SidebarView::Remote => self.focus_remote(window, cx),
            SidebarView::ExtensionView(id) => {
                if let Some(view) = self.sidebar.extension_views.get(&id) {
                    window.focus(&view.focus_handle(cx), cx);
                }
            }
            SidebarView::Extensions => self.focus_extensions(window, cx),
            SidebarView::Scratchpad => {
                // Showing it reads the files again, for another window may have changed them.
                self.sync_scratch_project(cx);
                self.scratch.library.update(cx, Library::refresh);
                self.scratch
                    .panel
                    .update(cx, |panel, cx| panel.focus_search(window, cx));
            }
        }
    }

    /// The Source Control section of the folder `root`, which reads its
    /// repository, on this computer or on the host the folder is on.
    pub(super) fn new_scm_section(
        root: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ScmSection {
        let panel = cx.new(|cx| ScmPanel::new(window, cx));
        let limits = local_history::limits(&settings::settings(cx).local_history);
        panel.update(cx, |panel, cx| {
            panel.set_history(limits);
            panel.set_root(Some(root.to_path_buf()), cx);
        });
        let root = root.to_path_buf();
        let events = cx.subscribe_in(&panel, window, move |this, _, event, window, cx| {
            // What the panel asks is about its own repository, which the commands that follow
            // find through the folder worked in last.
            this.focused_root = Some(root.clone());
            match event {
                ScmEvent::OpenFile(path) => this.open_path(path.clone(), window, cx),
                ScmEvent::OpenChanges { path, staged } => {
                    this.open_scm_diff(path, *staged, window, cx);
                }
                ScmEvent::Changed => this.refresh_git(cx),
                ScmEvent::Stash(request) => this.handle_stash_request(request, window, cx),
                ScmEvent::ShowCommitGraph => this.open_commit_graph(window, cx),
            }
        });
        ScmSection {
            panel,
            _events: events,
        }
    }

    /// Reacts to a press on the sidebar's edge: a drag starts, a double
    /// click restores the default width.
    fn press_edge(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.sidebar.resizing = true,
            Press::Reset => self.sidebar.width = px(SIDEBAR_WIDTH_DEFAULT),
        }
        cx.notify();
    }

    /// Follows the pointer while the sidebar edge is dragged. Registered on
    /// the workspace root so the drag keeps working past the handle.
    pub(super) fn resize_sidebar(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar.resizing {
            return;
        }
        if event.dragging() {
            // The width is kept as it is at a zoom of one, which the pointer is not,
            // and the sidebar starts where the rail ends. It stops short of the room the
            // editor area keeps, as the sidebar is drawn.
            let rail = rail::width(cx);
            let room = sidebar_room(zoom::unscale(window.viewport_size().width.as_f32()), rail);
            self.sidebar.width = (event.position.x / zoom::factor() - px(rail))
                .clamp(px(*SIDEBAR_WIDTH.start()), px(*SIDEBAR_WIDTH.end()))
                .min(px(room.max(*SIDEBAR_WIDTH.start())));
        } else {
            self.sidebar.resizing = false;
        }
        cx.notify();
    }

    /// What the header names: the folder over its tree, the workspace over
    /// its folders, or the view.
    fn sidebar_title(&self, cx: &App) -> SharedString {
        match (self.sidebar.view, self.projects.as_slice()) {
            (SidebarView::Explorer, [_]) => self
                .folder_names()
                .first()
                .cloned()
                .unwrap_or_default()
                .into(),
            (SidebarView::Explorer, [_, ..]) => self
                .workspace_name()
                .unwrap_or_else(|| "Explorer".to_owned())
                .into(),
            (SidebarView::Explorer, []) => "Explorer".into(),
            (SidebarView::Search, _) => "Search".into(),
            (SidebarView::SourceControl, _) => "Source control".into(),
            (SidebarView::Testing, _) => "Testing".into(),
            (SidebarView::Debug, _) => "Run and debug".into(),
            (SidebarView::Bookmarks, _) => "Bookmarks".into(),
            (SidebarView::Scratchpad, _) => "Scratchpad".into(),
            (SidebarView::Requests, _) => "Requests".into(),
            (SidebarView::Remote, _) => "Remote".into(),
            (SidebarView::ExtensionView(id), _) => extensions::view_title(id, cx),
            (SidebarView::Extensions, _) => "Extensions".into(),
        }
    }

    pub(super) fn render_sidebar(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.sidebar_width(window, cx);
        let theme = cx.theme().clone();
        let view = self.sidebar.view;
        let title = self.sidebar_title(cx);

        // With several folders the explorer's tools are on each section's header instead.
        let tools = match (view, self.projects.as_slice()) {
            (SidebarView::Explorer, [project]) => project_panel::tools(&project.panel, cx),
            (SidebarView::Search, _) => search_panel::tools(&self.search_panel),
            (SidebarView::SourceControl, _) => self
                .active_project(cx)
                .map(|project| scm_panel::tools(&project.scm.panel))
                .unwrap_or_default(),
            (SidebarView::Bookmarks, _) => bookmarks_panel::tools(&self.bookmarks.panel),
            (SidebarView::Testing, [_, ..]) => self
                .active_project(cx)
                .map(|project| testing_panel::tools(&project.tests.panel))
                .unwrap_or_default(),
            (SidebarView::Scratchpad, _) => scratchpad::tools(&self.scratch.panel),
            (SidebarView::Requests, _) => chirp::tools(&self.requests.panel, cx),
            (SidebarView::Remote, _) => crate::remote_panel::tools(&self.remote.panel),
            (SidebarView::Extensions, _) => {
                crate::extensions_panel::tools(&self.extensions_ui.panel)
            }
            (SidebarView::ExtensionView(id), _) => self
                .sidebar
                .extension_views
                .get(&id)
                .map(|view| crate::extension_views::tools(view, id, cx))
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let header = self.render_sidebar_header(title, tools, width, cx);
        // The views drop what is secondary from their rows as the sidebar narrows.
        vireo_ui::sidebar::set_width(width.as_f32(), cx);

        let body: AnyElement = match view {
            SidebarView::Search => self.render_search(),
            SidebarView::Explorer | SidebarView::Testing if self.projects.is_empty() => {
                no_folder(cx).into_any_element()
            }
            SidebarView::Debug => self.debug.panel.clone().into_any_element(),
            SidebarView::Bookmarks => self.bookmarks.panel.clone().into_any_element(),
            SidebarView::Scratchpad => self.scratch.panel.clone().into_any_element(),
            SidebarView::Requests => self.requests.panel.clone().into_any_element(),
            SidebarView::Remote => self.remote.panel.clone().into_any_element(),
            SidebarView::ExtensionView(id) => self.extension_view(id, cx).into_any_element(),
            SidebarView::Extensions => self.extensions_ui.panel.clone().into_any_element(),
            // Source Control reads "no repository" for itself without a folder.
            SidebarView::SourceControl if self.projects.is_empty() => div().into_any_element(),
            view => self.render_sections(view, cx),
        };

        div()
            .relative()
            .track_focus(&self.sidebar.focus)
            .flex_none()
            .h_full()
            .w(zoomed(width.as_f32()))
            .child(
                v_flex()
                    .size_full()
                    .bg(theme.sidebar)
                    .text_color(theme.sidebar_foreground)
                    .border_r_1()
                    .border_color(theme.sidebar_border)
                    .child(header)
                    .child(div().flex_1().min_h_0().child(body)),
            )
            .child(
                ResizeHandle::new("sidebar-resize", Edge::Right)
                    .active(self.sidebar.resizing)
                    .on_press(
                        cx.listener(|this, press: &Press, _, cx| this.press_edge(*press, cx)),
                    ),
            )
            .into_any_element()
    }
}

fn no_folder(cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    EmptyState::new(IconName::FolderOpen, "No folder open")
        .hint("Open a folder to browse and edit its files.")
        .action(
            LinkButton::new("open-folder", "Open folder")
                .icon(IconName::FolderOpen)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_folder(&OpenFolder, window, cx);
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The width of the rail, at a zoom of one.
    const RAIL: f32 = 40.0;

    #[test]
    fn a_wide_window_keeps_the_width_that_was_chosen() {
        assert!((fit_sidebar(260.0, 1280.0, RAIL) - 260.0).abs() < f32::EPSILON);
        assert!((fit_sidebar(640.0, 1280.0, RAIL) - 640.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_narrow_window_leaves_the_editor_area_its_room() {
        let width = fit_sidebar(260.0, 520.0, RAIL);
        assert!((width - 160.0).abs() < f32::EPSILON);
        assert!((520.0 - RAIL - width - EDITOR_AREA_MIN).abs() < f32::EPSILON);
    }

    #[test]
    fn the_sidebar_is_never_squeezed_below_its_floor() {
        for window in [200.0, 320.0, 480.0] {
            let width = fit_sidebar(260.0, window, RAIL);
            assert!(width >= SIDEBAR_WIDTH_SQUEEZED, "{window}: {width}");
        }
        // A width chosen below the floor is not widened.
        assert!((fit_sidebar(100.0, 300.0, RAIL) - 100.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_chosen_width_comes_back_with_the_window() {
        let chosen = 300.0;
        assert!(fit_sidebar(chosen, 500.0, RAIL) < chosen);
        assert!((fit_sidebar(chosen, 900.0, RAIL) - chosen).abs() < f32::EPSILON);
    }

    #[test]
    fn a_window_without_a_rail_gives_the_room_to_the_sidebar() {
        assert!(sidebar_room(520.0, 0.0) > sidebar_room(520.0, RAIL));
    }
}
