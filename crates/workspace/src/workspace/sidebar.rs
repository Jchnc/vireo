//! The left sidebar: the file tree and project search, one at a time.

use vireo_ui::gpui::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, h_flex, v_flex,
};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    Action, AnyElement, Context, CursorStyle, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::Workspace;
use crate::actions::{
    OpenFolder, ShowExplorer, ShowReplace, ShowSearch, ShowSourceControl, ToggleSidebar,
};
use crate::keybindings::with_shortcut;
use crate::scm_panel::ScmPanel;
use crate::search_panel::SearchPanel;
use crate::tab_bar;
use vireo_ui::gpui::assets::IconName as Lucide;

const MIN_WIDTH: f32 = 170.0;
const MAX_WIDTH: f32 = 640.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SidebarView {
    Explorer,
    Search,
    SourceControl,
}

pub(super) struct Sidebar {
    pub(super) visible: bool,
    pub(super) view: SidebarView,
    pub(super) width: Pixels,
    pub(super) resizing: bool,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            visible: false,
            view: SidebarView::Explorer,
            width: px(260.0),
            resizing: false,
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

    fn show_view(&mut self, view: SidebarView, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.visible = true;
        self.sidebar.view = view;
        self.focus_sidebar(window, cx);
        cx.notify();
    }

    fn focus_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        }
    }

    fn start_resize(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar.resizing = true;
        cx.stop_propagation();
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
            self.sidebar.width = event.position.x.clamp(px(MIN_WIDTH), px(MAX_WIDTH));
        } else {
            self.sidebar.resizing = false;
        }
        cx.notify();
    }

    pub(super) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let view = self.sidebar.view;
        let title: SharedString = match (view, &self.project) {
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
            (SidebarView::SourceControl, _) => match &self.git.branch {
                Some(branch) => format!("SOURCE CONTROL · {branch}").into(),
                None => "SOURCE CONTROL".into(),
            },
        };

        let header = h_flex()
            .h(px(tab_bar::HEIGHT))
            .flex_none()
            .pl_3()
            .pr_1p5()
            .gap_0p5()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.muted_foreground)
                    .child(title),
            )
            .child(switchers(view, &theme, cx));

        let body: AnyElement = match (view, &self.project) {
            (SidebarView::Explorer, Some(project)) => project.panel.clone().into_any_element(),
            (SidebarView::Explorer, None) => no_folder(&theme, cx).into_any_element(),
            (SidebarView::Search, _) => self.render_search(),
            (SidebarView::SourceControl, _) => self.scm.0.clone().into_any_element(),
        };

        div()
            .relative()
            .flex_none()
            .h_full()
            .w(self.sidebar.width)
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
            // A grab area wider than the visible border, centered on it.
            .child(
                div()
                    .id("sidebar-resize")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(px(-3.0))
                    .w(px(6.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .when(self.sidebar.resizing, |el| {
                        el.child(div().mx_auto().w(px(2.0)).h_full().bg(theme.ring))
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::start_resize)),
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
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let Switch {
        id,
        icon,
        target,
        tip,
        action,
    } = switch;
    let active = current == target;
    let hover = theme.list_hover;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(if active {
            theme.foreground
        } else {
            theme.muted_foreground
        })
        .when(active, |el| el.bg(theme.list_active))
        .when(!active, |el| el.hover(move |style| style.bg(hover)))
        .child(Icon::new(icon).with_size(px(15.0)))
        .tooltip(vireo_ui::tooltip(with_shortcut(tip, &*action(), cx)))
        .on_click(cx.listener(move |this, _, window, cx| this.show_view(target, window, cx)))
}

fn no_folder(theme: &Theme, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let (background, foreground) = (theme.primary, theme.primary_foreground);
    v_flex()
        .p_3()
        .gap_3()
        .text_size(px(12.5))
        .child(
            div()
                .text_color(theme.muted_foreground)
                .child("No folder is open."),
        )
        .child(
            div()
                .id("open-folder")
                .flex()
                .items_center()
                .justify_center()
                .h(px(28.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .bg(background)
                .text_color(foreground)
                .hover(|style| style.opacity(0.9))
                .child("Open Folder")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_folder(&OpenFolder, window, cx);
                })),
        )
}

/// The buttons that switch the sidebar between its views.
fn switchers(
    view: SidebarView,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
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
            theme,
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
            theme,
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
            theme,
            cx,
        ))
}
