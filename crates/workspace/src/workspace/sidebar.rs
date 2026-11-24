//! The left sidebar: the file tree and project search, one at a time.

use vireo_ui::gpui::component::{ActiveTheme as _, IconName, Theme, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _,
    FontWeight, InteractiveElement as _, IntoElement, MouseMoveEvent, ParentElement as _, Pixels,
    SharedString, Styled, Subscription, Window, div, px,
};

use vireo_ui::form::{Button, ButtonKind, FieldSize, IconButton};
use vireo_ui::{Edge, Press, ResizeHandle};

use super::Workspace;
use crate::actions::{
    CollapseAllFolders, OpenFolder, RefreshExplorer, RevealActiveFile, ShowDebug, ShowExplorer,
    ShowReplace, ShowSearch, ShowSourceControl, ShowTesting, ToggleSidebar,
};
use crate::keybindings::with_shortcut;
use crate::project_panel::{self, ProjectPanel};
use crate::scm_panel::{ScmEvent, ScmPanel};
use crate::search_panel::SearchPanel;
use crate::tab_bar;
use crate::testing_panel;
use crate::view_state::{SIDEBAR_WIDTH, SIDEBAR_WIDTH_DEFAULT};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::zoom::{self, zoomed};

/// The group of the header, whose hover shows the explorer's tools.
const HEADER: &str = "sidebar-header";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarView {
    Explorer,
    Search,
    SourceControl,
    Testing,
    Debug,
}

pub(super) struct Sidebar {
    pub(super) visible: bool,
    pub(super) view: SidebarView,
    pub(super) width: Pixels,
    pub(super) resizing: bool,
    /// Tracks whether the focus is anywhere inside the sidebar.
    pub(super) focus: FocusHandle,
}

impl Sidebar {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            visible: false,
            view: SidebarView::Explorer,
            width: px(SIDEBAR_WIDTH_DEFAULT),
            resizing: false,
            focus: cx.focus_handle(),
        }
    }
}

impl Workspace {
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

    /// Shows the explorer and runs `run` on its tree, when a folder is open.
    fn with_explorer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut ProjectPanel, &mut Context<ProjectPanel>),
    ) {
        let Some(project) = &self.project else {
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

    fn show_view(&mut self, view: SidebarView, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.visible = true;
        self.sidebar.view = view;
        self.focus_sidebar(window, cx);
        cx.notify();
    }

    pub(super) fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sidebar.view {
            SidebarView::Explorer => {
                if let Some(project) = &self.project {
                    let handle = project.panel.focus_handle(cx);
                    window.focus(&handle, cx);
                }
            }
            SidebarView::Search => self.focus_search(window, cx),
            SidebarView::SourceControl => {
                let handle = self.scm.0.focus_handle(cx);
                window.focus(&handle, cx);
                self.scm.0.update(cx, ScmPanel::refresh);
            }
            SidebarView::Testing => {
                let handle = self.testing.panel.focus_handle(cx);
                window.focus(&handle, cx);
            }
            SidebarView::Debug => {
                let handle = self.debug.panel.focus_handle(cx);
                window.focus(&handle, cx);
            }
        }
    }

    pub(super) fn new_scm_panel(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<ScmPanel>, Subscription) {
        let panel = cx.new(|cx| ScmPanel::new(window, cx));
        let events = cx.subscribe_in(&panel, window, |this, _, event, window, cx| match event {
            ScmEvent::OpenFile(path) => this.open_path(path.clone(), window, cx),
            ScmEvent::OpenChanges { path, staged } => {
                this.open_scm_diff(path, *staged, window, cx);
            }
            ScmEvent::Changed => this.refresh_git(cx),
            ScmEvent::Stash(request) => this.handle_stash_request(request, window, cx),
            ScmEvent::ShowCommitGraph => this.open_commit_graph(window, cx),
        });
        (panel, events)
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
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar.resizing {
            return;
        }
        if event.dragging() {
            // The width is kept as it is at a zoom of one, which the pointer is not.
            self.sidebar.width = (event.position.x / zoom::factor())
                .clamp(px(*SIDEBAR_WIDTH.start()), px(*SIDEBAR_WIDTH.end()));
        } else {
            self.sidebar.resizing = false;
        }
        cx.notify();
    }

    /// What the header names: the folder over its tree, or the view.
    fn sidebar_title(&self) -> SharedString {
        match (self.sidebar.view, &self.project) {
            (SidebarView::Explorer, Some(project)) => project
                .root
                .file_name()
                .map_or_else(
                    || project.root.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                )
                .to_uppercase()
                .into(),
            (SidebarView::Explorer, None) => "EXPLORER".into(),
            (SidebarView::Search, _) => "SEARCH".into(),
            (SidebarView::SourceControl, _) => "SOURCE CONTROL".into(),
            (SidebarView::Testing, _) => "TESTING".into(),
            (SidebarView::Debug, _) => "RUN AND DEBUG".into(),
        }
    }

    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.sidebar.view;
        let title = self.sidebar_title();

        // The explorer's tools lie over the title while the pointer is on
        // the header, so they cost no room when it is not.
        let tools = match (view, &self.project) {
            (SidebarView::Explorer, Some(project)) => {
                Some(project_panel::tools(&project.panel, cx).into_any_element())
            }
            (SidebarView::Testing, Some(_)) => {
                Some(testing_panel::tools(&self.testing.panel).into_any_element())
            }
            _ => None,
        };
        let has_tools = tools.is_some();
        let header = h_flex()
            .group(HEADER)
            .h(zoomed(tab_bar::height(cx)))
            .flex_none()
            .pl_3()
            .pr_1p5()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(zoomed(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .when(has_tools, |el| el.group_hover(HEADER, Styled::invisible))
                            .child(title),
                    )
                    .when_some(tools, |el, tools| {
                        el.child(
                            h_flex()
                                .absolute()
                                .inset_0()
                                .justify_end()
                                .invisible()
                                .group_hover(HEADER, Styled::visible)
                                .child(tools),
                        )
                    }),
            )
            .child(switchers(view, cx));

        let body: AnyElement = match (view, &self.project) {
            (SidebarView::Explorer, Some(project)) => project.panel.clone().into_any_element(),
            (SidebarView::Explorer | SidebarView::Testing, None) => {
                no_folder(&theme, cx).into_any_element()
            }
            (SidebarView::Search, _) => self.render_search(),
            (SidebarView::SourceControl, _) => self.scm.0.clone().into_any_element(),
            (SidebarView::Testing, Some(_)) => self.render_testing(cx),
            (SidebarView::Debug, _) => self.debug.panel.clone().into_any_element(),
        };

        div()
            .relative()
            .track_focus(&self.sidebar.focus)
            .flex_none()
            .h_full()
            .w(zoomed(self.sidebar.width.as_f32()))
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

#[derive(Clone, Copy)]
struct Switch {
    id: &'static str,
    icon: Lucide,
    target: SidebarView,
    tip: &'static str,
    action: fn() -> Box<dyn Action>,
}

fn switcher(
    switch: Switch,
    current: SidebarView,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let Switch {
        id,
        icon,
        target,
        tip,
        action,
    } = switch;
    IconButton::new(id, icon)
        .size(FieldSize::Small)
        .toggled(current == target)
        .tooltip(with_shortcut(tip, &*action(), cx))
        .on_click(cx.listener(move |this, _, window, cx| this.show_view(target, window, cx)))
}

fn no_folder(theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    v_flex()
        .p_3()
        .gap_3()
        .text_size(zoomed(12.5))
        .child(
            div()
                .text_color(theme.muted_foreground)
                .child("No folder is open."),
        )
        .child(
            Button::new("open-folder", "Open Folder")
                .kind(ButtonKind::Primary)
                .full_width()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_folder(&OpenFolder, window, cx);
                })),
        )
}

/// The buttons that switch the sidebar between its views.
fn switchers(view: SidebarView, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    h_flex()
        .gap_0p5()
        .child(switcher(
            Switch {
                id: "show-explorer",
                icon: IconName::FolderClosed.into(),
                target: SidebarView::Explorer,
                tip: "Explorer",
                action: || Box::new(ShowExplorer),
            },
            view,
            cx,
        ))
        .child(switcher(
            Switch {
                id: "show-search",
                icon: IconName::Search.into(),
                target: SidebarView::Search,
                tip: "Search",
                action: || Box::new(ShowSearch),
            },
            view,
            cx,
        ))
        .child(switcher(
            Switch {
                id: "show-source-control",
                icon: Lucide::GitBranch,
                target: SidebarView::SourceControl,
                tip: "Source Control",
                action: || Box::new(ShowSourceControl),
            },
            view,
            cx,
        ))
        .child(switcher(
            Switch {
                id: "show-testing",
                icon: Lucide::FlaskConical,
                target: SidebarView::Testing,
                tip: "Testing",
                action: || Box::new(ShowTesting),
            },
            view,
            cx,
        ))
        .child(switcher(
            Switch {
                id: "show-debug",
                icon: Lucide::Bug,
                target: SidebarView::Debug,
                tip: "Run and Debug",
                action: || Box::new(ShowDebug),
            },
            view,
            cx,
        ))
}
