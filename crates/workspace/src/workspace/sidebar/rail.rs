//! The view rail: a slim column of plain icons down the window's left edge
//! that switches the sidebar between its views.
//!
//! It is as quiet as the title bar above it: the icons are muted and have no
//! boxes, the view showing wears the foreground color and a short accent
//! mark on the edge of the window, and the settings gear sits at the foot.

use vireo_ui::form::{FieldSize, IconButton};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Theme, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{App, Context, Div, IntoElement, ParentElement as _, Styled as _, div, px};
use vireo_ui::zoom::{scale, zoomed};

use super::Workspace;
use super::switch::SWITCHES;
use crate::actions::OpenSettings;
use crate::keybindings::with_shortcut;
use crate::settings;

/// The width of the rail, at a zoom of one.
pub(crate) const WIDTH: f32 = 40.0;
/// The height of the slot of an icon, at a zoom of one; the button in it is
/// a little smaller, which leaves the gap between two.
const SLOT: f32 = 36.0;
/// The height of the accent mark of the view showing.
const MARK_HEIGHT: f32 = 16.0;
/// The width of the accent mark.
const MARK_WIDTH: f32 = 2.0;
/// The width of the hairline above the settings gear.
const HAIRLINE: f32 = 16.0;

/// How wide the rail is in the settings in effect, at a zoom of one: nothing
/// while it is turned off.
pub(crate) fn width(cx: &App) -> f32 {
    if settings::view_rail(cx) { WIDTH } else { 0.0 }
}

/// How wide the rail is on screen, which follows the zoom.
pub(crate) fn scaled_width(cx: &App) -> f32 {
    scale(width(cx))
}

impl Workspace {
    /// The rail for the window's left edge.
    pub(crate) fn render_view_rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let views: Vec<_> = SWITCHES
            .iter()
            .map(|switch| {
                let shows = self.sidebar.visible && self.sidebar.view == switch.target;
                slot(shows, &theme).child(switch.button(FieldSize::Large, shows, cx))
            })
            .collect();

        let gear = IconButton::new("view-settings", Lucide::Settings)
            .size(FieldSize::Large)
            .tooltip(with_shortcut("Settings", &OpenSettings, cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_settings(&OpenSettings, window, cx);
            }));

        v_flex()
            .flex_none()
            .h_full()
            .w(zoomed(WIDTH))
            .pt_1()
            .pb_1p5()
            .bg(theme.title_bar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .children(views)
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .h(px(1.0))
                    .w(zoomed(HAIRLINE))
                    .mx_auto()
                    .mb_1p5()
                    .bg(theme.sidebar_border),
            )
            .child(slot(false, &theme).child(gear))
    }
}

/// The slot of one icon: the button centered in the rail, with the accent
/// mark on the window's edge while `shown`.
fn slot(shown: bool, theme: &Theme) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w_full()
        .h(zoomed(SLOT))
        .when(shown, |el| {
            el.child(
                div()
                    .absolute()
                    .left_0()
                    .top(zoomed((SLOT - MARK_HEIGHT) / 2.0))
                    .w(zoomed(MARK_WIDTH))
                    .h(zoomed(MARK_HEIGHT))
                    .rounded_r(px(MARK_WIDTH))
                    .bg(theme.primary),
            )
        })
}
