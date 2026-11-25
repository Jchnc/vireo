//! The header every view of the left sidebar shares.
//!
//! One row, level with the tab bar: the view's title on the left and the
//! view's own tools on the right. The tools thin out into a "…" menu as the
//! sidebar narrows, so the title is never pushed out. Views are switched
//! from the view rail; with `workbench.view_rail` off the row also carries
//! a compact switcher of plain icons in place of the title.

use vireo_ui::form::FieldSize;
use vireo_ui::gpui::component::{ActiveTheme as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use vireo_ui::tool_strip::{Tool, ToolStrip};
use vireo_ui::zoom::zoomed;

use super::Workspace;
use super::switch::SWITCHES;
use crate::settings;
use crate::tab_bar;

/// How many tools are drawn as buttons before the rest go to the menu.
const INLINE_TOOLS: usize = 3;
/// What the title keeps of the row, at a zoom of one, so that a name still reads.
const TITLE_ROOM: f32 = 76.0;
/// What the row's padding and the gap before the tools take, at a zoom of one.
const ROW_MARGIN: f32 = 22.0;
/// The width of the compact switcher: five small buttons and the gaps between.
const SWITCHER_WIDTH: f32 = 5.0 * 24.0 + 4.0 * SWITCHER_GAP;
/// The gap between the buttons of the compact switcher.
const SWITCHER_GAP: f32 = 2.0;
/// The width of the accent mark under the view showing, in the compact switcher.
const MARK_WIDTH: f32 = 14.0;
/// The height of that mark.
const MARK_HEIGHT: f32 = 2.0;

impl Workspace {
    /// The header over the view shown: `title`, or the compact switcher when
    /// there is no rail, and `tools`.
    pub(super) fn render_sidebar_header(
        &self,
        title: SharedString,
        tools: Vec<Tool>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let railed = settings::view_rail(cx);
        let leading: AnyElement = if railed {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(zoomed(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title)
                .into_any_element()
        } else {
            self.compact_switcher(cx).into_any_element()
        };
        let taken = if railed { TITLE_ROOM } else { SWITCHER_WIDTH };
        let room = self.sidebar.width.as_f32() - taken - ROW_MARGIN;

        h_flex()
            .h(zoomed(tab_bar::height(cx)))
            .flex_none()
            .items_center()
            .gap_1()
            .pl(zoomed(if railed { 12.0 } else { 6.0 }))
            .pr_1p5()
            .border_b_1()
            .border_color(theme.sidebar_border)
            .child(leading)
            .when(!railed, |row| row.child(div().flex_1()))
            .child(
                ToolStrip::new("sidebar-tools", tools)
                    .inline(INLINE_TOOLS)
                    .room(room),
            )
    }

    /// The five views as plain small icons, for the header of a sidebar
    /// without a rail. The view showing has an accent mark along the foot of
    /// the row, as the tabs of the strip have.
    fn compact_switcher(&self, cx: &mut Context<Self>) -> Div {
        let accent = cx.theme().primary;
        let views = SWITCHES.iter().map(|switch| {
            let shows = self.sidebar.view == switch.target;
            div()
                .relative()
                .flex_none()
                .h(zoomed(tab_bar::height(cx)))
                .flex()
                .items_center()
                .child(switch.button(FieldSize::Small, shows, cx))
                .when(shows, |slot| {
                    slot.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left(zoomed((24.0 - MARK_WIDTH) / 2.0))
                            .w(zoomed(MARK_WIDTH))
                            .h(zoomed(MARK_HEIGHT))
                            .rounded_t(px(MARK_HEIGHT))
                            .bg(accent),
                    )
                })
        });
        h_flex()
            .flex_none()
            .gap(zoomed(SWITCHER_GAP))
            .children(views)
    }
}
