//! The view rail: a slim column of plain icons down the window's left edge
//! that switches the sidebar between its views.
//!
//! It is as quiet as the title bar above it: the icons are muted and have no
//! boxes, and the view showing wears the foreground color and a short accent
//! mark on the edge of the window. Which views it offers, and in what order,
//! is the user's: a right click on it opens the menu that says, and an icon
//! can be dragged to another place.

use vireo_ui::form::FieldSize;
use vireo_ui::gpui::component::{ActiveTheme as _, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    App, Context, Div, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use vireo_ui::zoom::{scale, zoomed};

use super::Workspace;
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
        // The window's accent marks the view showing, which is the accent of the theme without one.
        let mark = self.accent_color(cx).unwrap_or(theme.primary);
        let views: Vec<_> = self
            .shown_switches(cx)
            .into_iter()
            .map(|switch| {
                let shows = self.sidebar.visible && self.sidebar.view == switch.target;
                let cell = slot(shows, mark).child(switch.button(FieldSize::Large, shows, cx));
                let cell = switch.with_badge(cell, cx);
                switch.arrangeable(cell, cx)
            })
            .collect();

        let rail = v_flex()
            .id("view-rail")
            .flex_none()
            .h_full()
            .w(zoomed(WIDTH))
            .pt_1()
            .pb_1p5()
            // Extensions add views, and a window too short for all of them scrolls the rail.
            .overflow_y_scroll()
            .bg(theme.title_bar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .children(views);
        Self::with_views_menu(rail, cx)
    }
}

/// The slot of one icon: the button centered in the rail, with the accent
/// mark in `mark` on the window's edge while `shown`.
fn slot(shown: bool, mark: Hsla) -> Div {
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
                    .bg(mark),
            )
        })
}
