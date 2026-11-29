//! How the request and its answer share the tab: one under the other, or side by side when the
//! tab is wide, with a handle between them that resizes them and returns them to their shares
//! on a double click.

use std::cell::Cell;
use std::rc::Rc;

use vireo_ui::gpui::component::ActiveTheme as _;
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Bounds, Context, IntoElement, ParentElement as _, Pixels, Point, Size, Styled as _,
    WeakEntity, canvas, div, px, relative,
};
use vireo_ui::zoom::zoomed;
use vireo_ui::{Edge, Press, ResizeHandle, follow_pointer};

use super::hub::{SHARE, SHARE_DEFAULT};
use super::view::ChirpView;

/// How wide the tab must be for the answer to sit beside the request.
pub(super) const SIDE_BY_SIDE_WIDTH: f32 = 880.0;
/// The least of the height the request keeps when they are stacked.
const MIN_REQUEST_HEIGHT: f32 = 230.0;
/// The least of the height the answer keeps when they are stacked.
const MIN_RESPONSE_HEIGHT: f32 = 140.0;
/// The least of the width each keeps when they are side by side.
const MIN_SIDE_WIDTH: f32 = 300.0;

/// Notes the size of the room the request and its answer share each time it is drawn, and draws
/// it again when that changed, since what fits in it follows. Fills its parent, which must be
/// positioned.
pub(super) fn measure(
    area: Rc<Cell<Size<Pixels>>>,
    view: WeakEntity<ChirpView>,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            if area.get() == bounds.size {
                return;
            }
            area.set(bounds.size);
            let view = view.clone();
            window.defer(cx, move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        },
    )
    .absolute()
    .size_full()
}

impl ChirpView {
    /// Whether the answer sits beside the request: the tab is wide enough and it was asked for.
    pub(super) fn side_by_side(&self, cx: &vireo_ui::gpui::App) -> bool {
        self.hub.read(cx).split.side_by_side
            && f32::from(self.area.get().width) >= SIDE_BY_SIDE_WIDTH * vireo_ui::zoom::factor()
    }

    /// Whether the tab is too narrow for the bar to spell its buttons out.
    pub(super) fn compact(&self) -> bool {
        let width = f32::from(self.area.get().width);
        width > 0.0 && width < 620.0 * vireo_ui::zoom::factor()
    }

    /// Puts the answer beside the request, or under it.
    pub(super) fn toggle_layout(&mut self, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.split.side_by_side = !hub.split.side_by_side;
            cx.notify();
        });
    }

    fn set_share(&mut self, share: f32, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.split.share = share;
            hub.split = hub.split.sanitized();
            cx.notify();
        });
    }

    /// A press on the handle: a drag starts, a double click returns the shares.
    fn press_handle(&mut self, press: Press, cx: &mut Context<Self>) {
        match press {
            Press::Drag => self.resizing = true,
            Press::Reset => self.set_share(SHARE_DEFAULT, cx),
        }
        cx.notify();
    }

    /// Follows the pointer while the handle is dragged.
    fn drag_to(&mut self, pointer: Point<Pixels>, area: Bounds<Pixels>, cx: &mut Context<Self>) {
        let side = self.side_by_side(cx);
        let (at, length, least_before, least_after) = if side {
            (
                pointer.x - area.left(),
                area.size.width,
                MIN_SIDE_WIDTH,
                MIN_SIDE_WIDTH,
            )
        } else {
            (
                pointer.y - area.top(),
                area.size.height,
                MIN_REQUEST_HEIGHT,
                MIN_RESPONSE_HEIGHT,
            )
        };
        let share = share_at(
            f32::from(at),
            f32::from(length),
            (least_before, least_after),
            vireo_ui::zoom::factor(),
        );
        self.set_share(share, cx);
    }

    /// The request and its answer, and the handle between them.
    pub(super) fn render_content(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        let side = self.side_by_side(cx);
        let share = self.hub.read(cx).split.share;
        let edge = if side { Edge::Left } else { Edge::Top };
        let request = self.render_request(cx);
        let response = self.render_response(cx);
        let room = f32::from(self.area.get().height);
        let first = div().flex_none().overflow_hidden().map(|el| {
            if side {
                el.w(relative(share)).min_w(zoomed(MIN_SIDE_WIDTH))
            } else if room > 0.0 {
                let zoom = vireo_ui::zoom::factor();
                let least = (MIN_REQUEST_HEIGHT * zoom, MIN_RESPONSE_HEIGHT * zoom);
                el.h(px(stacked_request(room, share, least)))
            } else {
                el.h(relative(share)).min_h(zoomed(MIN_REQUEST_HEIGHT))
            }
        });
        let second = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .border_color(border)
            .map(|el| {
                if side {
                    el.min_w(zoomed(MIN_SIDE_WIDTH)).border_l_1()
                } else if room > 0.0 {
                    el.border_t_1()
                } else {
                    el.min_h(zoomed(MIN_RESPONSE_HEIGHT)).border_t_1()
                }
            })
            // The handle reaches past the border, which the answer's own clip must not cut.
            .child(div().size_full().overflow_hidden().child(response))
            .child(
                ResizeHandle::new("chirp-split", edge)
                    .active(self.resizing)
                    .on_press(cx.listener(|this, press: &Press, _, cx| {
                        this.press_handle(*press, cx);
                    })),
            );
        let content = div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .map(|el| if side { el.flex_row() } else { el.flex_col() })
            .child(first.child(request))
            .child(second)
            .child(measure(self.area.clone(), cx.entity().downgrade()));
        if self.resizing {
            content
                .child(follow_pointer(
                    cx.entity().downgrade(),
                    ChirpView::drag_to,
                    |this, cx| {
                        this.resizing = false;
                        cx.notify();
                    },
                ))
                .child(ResizeHandle::overlay(edge))
                .into_any_element()
        } else {
            content.into_any_element()
        }
    }
}

/// The height of the request when the request and its answer are stacked in `room` pixels: its
/// `share`, kept so that each keeps its least (given in pixels). When the room is too short for
/// both least sizes they are shrunk together, so that the answer is not pushed out of the tab and
/// the request, which scrolls, is not cut off below what it can scroll to.
fn stacked_request(room: f32, share: f32, least: (f32, f32)) -> f32 {
    if room >= least.0 + least.1 {
        (share * room).clamp(least.0, room - least.1)
    } else {
        room * least.0 / (least.0 + least.1)
    }
}

/// The share of a length of `length` pixels that lies before the pointer `at` pixels along it,
/// kept so that each side keeps its least (given at a zoom of one) and within [`SHARE`]. What is
/// too short for both least sizes is split down the middle.
fn share_at(at: f32, length: f32, least: (f32, f32), zoom: f32) -> f32 {
    let length = length.max(1.0);
    let low = (least.0 * zoom / length).max(*SHARE.start());
    let high = (1.0 - least.1 * zoom / length).min(*SHARE.end());
    if low < high {
        (at / length).clamp(low, high)
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_follows_the_pointer_between_the_limits() {
        assert!((share_at(400.0, 1000.0, (100.0, 100.0), 1.0) - 0.4).abs() < 1e-6);
        // Each side keeps its least.
        assert!((share_at(10.0, 1000.0, (150.0, 140.0), 1.0) - 0.15).abs() < 1e-6);
        assert!((share_at(990.0, 1000.0, (150.0, 140.0), 1.0) - *SHARE.end()).abs() < 1e-6);
        // The ends of the range hold when the least sizes are small.
        assert!((share_at(0.0, 1000.0, (10.0, 10.0), 1.0) - *SHARE.start()).abs() < 1e-6);
        assert!((share_at(1000.0, 1000.0, (10.0, 10.0), 1.0) - *SHARE.end()).abs() < 1e-6);
    }

    #[test]
    fn the_least_sizes_grow_with_the_zoom() {
        assert!((share_at(0.0, 1000.0, (200.0, 100.0), 1.5) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn stacked_the_request_keeps_its_share_between_the_least_sizes() {
        assert!((stacked_request(1000.0, 0.45, (230.0, 140.0)) - 450.0).abs() < 1e-3);
        assert!((stacked_request(1000.0, 0.1, (230.0, 140.0)) - 230.0).abs() < 1e-3);
        assert!((stacked_request(1000.0, 0.9, (230.0, 140.0)) - 860.0).abs() < 1e-3);
    }

    #[test]
    fn stacked_in_a_short_tab_both_shrink_and_both_stay_in_it() {
        let height = stacked_request(300.0, 0.45, (230.0, 140.0));
        assert!(height > 0.0 && height < 300.0);
        assert!((height - 300.0 * 230.0 / 370.0).abs() < 1e-3);
        // The answer gets what the request does not.
        assert!(300.0 - height > 0.0);
    }

    #[test]
    fn a_tab_too_small_for_both_sides_is_split_in_half() {
        assert!((share_at(10.0, 200.0, (150.0, 140.0), 1.0) - 0.5).abs() < f32::EPSILON);
        assert!((share_at(5.0, 0.0, (150.0, 140.0), 1.0) - 0.5).abs() < f32::EPSILON);
    }
}
