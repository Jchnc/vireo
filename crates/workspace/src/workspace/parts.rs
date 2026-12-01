//! The parts of the window that views of their own draw.
//!
//! A frame draws the whole window again, laying out and painting every element of it, unless a
//! view is cached and nothing told it to change: then what it drew last time is used as it
//! was. A cursor that blinks or a spinner that turns changes one editor or one status item, and
//! the frames of those, which come every half second and twenty times a second, were drawing
//! the title bar, the rail, the sidebar and the status bar over and over for it.
//!
//! Each of those four is a [`Part`] now, which asks the workspace for its content, as the
//! workspace used to put it in its own. A part is drawn again when the workspace says it changed,
//! and, for the status bar, when what it shows of the editor changed, which is not what a blink
//! or a scroll changes; and when something inside it asks for a frame of its own, as a spinner
//! does.

use vireo_editor_view::EditorView;
use vireo_ui::gpui::component::{h_flex, v_flex};
use vireo_ui::gpui::{
    AnyElement, AnyView, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels,
    Render, StyleRefinement, Styled as _, Subscription, WeakEntity, Window, div,
};
use vireo_ui::motion::{Showings, fade_in};
use vireo_ui::title_bar::{TitleBar, TitleRoom};
use vireo_ui::zoom::{crisp, zoomed};

use super::Workspace;
use super::sidebar::rail;
use crate::status_bar::{self, Shown};

/// Which part of the window a [`Part`] draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The content of the title bar, which the bar keeps its window controls around.
    Title,
    Rail,
    Sidebar,
    Status,
}

/// The status bar's editor, and what the bar showed of it.
struct Watched {
    editor: Entity<EditorView>,
    shown: Shown,
    _subscription: Subscription,
}

/// A part of the window, drawn by a view of its own, which the workspace draws the content of.
pub(super) struct Part {
    workspace: WeakEntity<Workspace>,
    kind: Kind,
    /// The editor the status bar shows, for the status bar only.
    watched: Option<Watched>,
    _workspace_changes: Subscription,
}

impl Part {
    fn new(kind: Kind, workspace: &Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            workspace: workspace.downgrade(),
            kind,
            watched: None,
            _workspace_changes: cx.observe(workspace, |_, _, cx| cx.notify()),
        }
    }

    /// Takes note of the editor the status bar was drawn for and what it showed of it, to draw
    /// it again when that changes and not otherwise.
    fn watch(&mut self, shown: Option<(Entity<EditorView>, Shown)>, cx: &mut Context<Self>) {
        let Some((editor, shown)) = shown else {
            self.watched = None;
            return;
        };
        match &mut self.watched {
            Some(watched) if watched.editor == editor => watched.shown = shown,
            _ => {
                let subscription = cx.observe(&editor, |this, editor, cx| {
                    let Some(watched) = &this.watched else {
                        return;
                    };
                    let view = editor.read(cx);
                    let language = view.language().map(|language| language.name());
                    if watched.shown != Shown::of(view.editor(), language) {
                        cx.notify();
                    }
                });
                self.watched = Some(Watched {
                    editor,
                    shown,
                    _subscription: subscription,
                });
            }
        }
    }
}

impl Render for Part {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(workspace) = self.workspace.upgrade() else {
            return div().into_any_element();
        };
        match self.kind {
            Kind::Title => {
                let title = workspace.update(cx, |this, cx| {
                    this.render_title(window, cx).into_any_element()
                });
                h_flex().size_full().child(title).into_any_element()
            }
            Kind::Rail => {
                let rail =
                    workspace.update(cx, |this, cx| this.render_view_rail(cx).into_any_element());
                v_flex().size_full().child(rail).into_any_element()
            }
            Kind::Sidebar => {
                let sidebar = workspace.update(cx, |this, cx| this.render_sidebar(window, cx));
                v_flex().size_full().child(sidebar).into_any_element()
            }
            Kind::Status => {
                let (bar, shown) = workspace.update(cx, |this, cx| this.render_status(window, cx));
                self.watch(shown, cx);
                v_flex().size_full().child(bar).into_any_element()
            }
        }
    }
}

/// The four parts of a window.
pub(super) struct Parts {
    title: Entity<Part>,
    /// How much room the title has in the bar.
    title_room: TitleRoom,
    rail: Entity<Part>,
    sidebar: Entity<Part>,
    status: Entity<Part>,
    /// When the sidebar and the bottom panel were shown, for them to fade in.
    sidebar_shown: Showings,
    panel_shown: Showings,
}

impl Parts {
    /// The views of a workspace's parts, which are drawn when it asks to be.
    pub(super) fn new(cx: &mut Context<Workspace>) -> Self {
        let workspace = cx.entity();
        let mut part = |kind| cx.new(|cx| Part::new(kind, &workspace, cx));
        Self {
            title: part(Kind::Title),
            title_room: TitleRoom::default(),
            rail: part(Kind::Rail),
            sidebar: part(Kind::Sidebar),
            status: part(Kind::Status),
            sidebar_shown: Showings::default(),
            panel_shown: Showings::default(),
        }
    }

    /// The title bar, the rail unless `rail` is off, the sidebar when it has a width to be
    /// shown at, before the zoom, and the status bar.
    pub(super) fn chrome(
        &self,
        rail: bool,
        sidebar: Option<Pixels>,
    ) -> (TitleBar, Option<AnyElement>, Option<AnyElement>, AnyElement) {
        let reveal = self.sidebar_shown.seen(sidebar.is_some());
        (
            TitleBar::new().child(self.title()),
            rail.then(|| self.rail()),
            sidebar.map(|width| self.sidebar(width, reveal)),
            self.status(),
        )
    }

    /// How many times the bottom panel was shown after being hidden, while it shows, for it to
    /// fade in each time.
    pub(super) fn panel_reveal(&self, visible: bool) -> Option<u32> {
        self.panel_shown.seen(visible)
    }

    /// How much room the title found in the bar.
    pub(super) fn title_room(&self) -> &TitleRoom {
        &self.title_room
    }

    /// The content of the title bar, which takes what is left of the bar's width.
    fn title(&self) -> AnyElement {
        cached(
            &self.title,
            StyleRefinement::default().flex_1().h_full().min_w_0(),
        )
    }

    fn rail(&self) -> AnyElement {
        cached(
            &self.rail,
            StyleRefinement::default()
                .flex_none()
                .h_full()
                .w(zoomed(rail::WIDTH)),
        )
    }

    /// The sidebar, `width` wide before the zoom.
    ///
    /// Shown again after being hidden, `reveal` has which time it is and the sidebar fades in,
    /// held in a box of its size so that nothing moves when it does.
    fn sidebar(&self, width: Pixels, reveal: Option<u32>) -> AnyElement {
        let style = StyleRefinement::default()
            .flex_none()
            .h_full()
            .w(zoomed(width.as_f32()));
        match reveal {
            Some(times) => fade_in(
                div()
                    .flex_none()
                    .h_full()
                    .w(zoomed(width.as_f32()))
                    .child(cached(
                        &self.sidebar,
                        StyleRefinement::default().size_full(),
                    )),
                ("sidebar-in", times),
            )
            .into_any_element(),
            None => cached(&self.sidebar, style),
        }
    }

    fn status(&self) -> AnyElement {
        cached(
            &self.status,
            StyleRefinement::default()
                .flex_none()
                .h(crisp(status_bar::HEIGHT)),
        )
    }
}

/// `part` as an element that is drawn again only when it asks to be, laid out in `style`.
fn cached(part: &Entity<Part>, style: StyleRefinement) -> AnyElement {
    AnyView::from(part.clone()).cached(style).into_any_element()
}
