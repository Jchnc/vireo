//! The header every view of the left sidebar shares.
//!
//! Two rows, which keeps what switches views apart from what the view
//! offers: a track of icons to change views, level with the tab bar, and
//! under it the view's own title with its tools. The tools thin out into a
//! "…" menu as the sidebar narrows, so the title is never pushed out.

use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex, v_flex};
use vireo_ui::gpui::{
    Action, Context, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};

use vireo_ui::form::{FieldSize, Segment, SegmentedControl};
use vireo_ui::tool_strip::{Tool, ToolStrip};
use vireo_ui::zoom::zoomed;

use super::{SidebarView, Workspace};
use crate::actions::{ShowDebug, ShowExplorer, ShowSearch, ShowSourceControl, ShowTesting};
use crate::keybindings::with_shortcut;
use crate::tab_bar;

/// How many tools are drawn as buttons before the rest go to the menu.
const INLINE_TOOLS: usize = 3;
/// What the title keeps of the row, at a zoom of one, so that a name still reads.
const TITLE_ROOM: f32 = 76.0;
/// What the row's padding and the gap before the tools take, at a zoom of one.
const ROW_MARGIN: f32 = 22.0;
/// The height of the title row, at a zoom of one.
const TITLE_ROW: f32 = 30.0;

/// A view the track switches to.
struct Switch {
    icon: Lucide,
    target: SidebarView,
    tip: &'static str,
    action: fn() -> Box<dyn Action>,
}

/// The views, in the order of the track.
const SWITCHES: [Switch; 5] = [
    Switch {
        icon: Lucide::FolderClosed,
        target: SidebarView::Explorer,
        tip: "Explorer",
        action: || Box::new(ShowExplorer),
    },
    Switch {
        icon: Lucide::Search,
        target: SidebarView::Search,
        tip: "Search",
        action: || Box::new(ShowSearch),
    },
    Switch {
        icon: Lucide::GitBranch,
        target: SidebarView::SourceControl,
        tip: "Source Control",
        action: || Box::new(ShowSourceControl),
    },
    Switch {
        icon: Lucide::FlaskConical,
        target: SidebarView::Testing,
        tip: "Testing",
        action: || Box::new(ShowTesting),
    },
    Switch {
        icon: Lucide::Bug,
        target: SidebarView::Debug,
        tip: "Run and Debug",
        action: || Box::new(ShowDebug),
    },
];

impl Workspace {
    /// The header over the view shown: the track of views, then `title` with `tools`.
    pub(super) fn render_sidebar_header(
        &self,
        title: SharedString,
        tools: Vec<Tool>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let current = SWITCHES
            .iter()
            .position(|switch| switch.target == self.sidebar.view)
            .unwrap_or_default();
        let views = SegmentedControl::new(
            "sidebar-views",
            SWITCHES.iter().map(|switch| {
                Segment::icon_only(
                    switch.icon,
                    with_shortcut(switch.tip, &*(switch.action)(), cx),
                )
            }),
        )
        .size(FieldSize::Small)
        .fill()
        .selected(current)
        .on_select(cx.listener(|this, index: &usize, window, cx| {
            if let Some(switch) = SWITCHES.get(*index) {
                this.show_view(switch.target, window, cx);
            }
        }));

        let room = self.sidebar.width.as_f32() - TITLE_ROOM - ROW_MARGIN;
        v_flex()
            .flex_none()
            .child(
                div()
                    .h(zoomed(tab_bar::height(cx)))
                    .flex()
                    .flex_none()
                    .items_center()
                    .px_2()
                    .border_b_1()
                    .border_color(theme.sidebar_border)
                    .child(views),
            )
            .child(
                h_flex()
                    .h(zoomed(TITLE_ROW))
                    .flex_none()
                    .items_center()
                    .pl_3()
                    .pr_1p5()
                    .gap_1()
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
                            .child(title),
                    )
                    .child(
                        ToolStrip::new("sidebar-tools", tools)
                            .inline(INLINE_TOOLS)
                            .room(room),
                    ),
            )
    }
}
