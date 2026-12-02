//! Controls in the title bar.
//!
//! The title bar is one big drag region: the window manager moves the window from any
//! point of it that does not take the pointer. On Windows the region is answered to the
//! system as the caption, and the system keeps every press on the caption for itself, so a
//! button drawn on the bar never sees its click. A control tells the bar that it takes the
//! pointer with [`TitleBarControl::in_title_bar`].
//!
//! The bar is as tall as the menus and buttons in it need at the zoom: [`height`] gives it, so
//! that what hangs under the bar (the toasts, the pickers) keeps clear of it at every zoom. The
//! [`TitleBar`] and its window controls are Vireo's own, because those of the component library
//! are 34 px wide whatever the zoom and turn into tall slivers in a bar that grows with it; here
//! a control is as wide as the bar is tall.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::{InteractiveElementExt as _, StyledExt as _, TextSelection};
use gpui_kit::component::{ActiveTheme as _, GlobalState, Icon, Sizable as _, window_corner_radii};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Decorations, Div, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseMoveEvent, ParentElement, Pixels, Render, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Window, WindowControlArea,
    WindowOptions, div,
};

use crate::measure::probe;
use crate::zoom::{crisp, zoomed};

/// How tall the title bar is before the zoom.
pub const HEIGHT: f32 = 34.0;

/// The height of the title bar at the zoom now.
pub fn height() -> Pixels {
    crisp(HEIGHT)
}

/// How big the text of the title is, before the zoom.
const TITLE_SIZE: f32 = 12.0;

/// How far the title keeps from what is beside it in the bar, before the zoom.
const TITLE_MARGIN: f32 = 10.0;

/// The space between two parts of the title, before the zoom.
const TITLE_GAP: f32 = 6.0;

/// The least width, before the zoom, the title has for its text: in less it would be a few letters
/// and an ellipsis, which is noise, and it is left out whole.
const TITLE_LEAST: f32 = 96.0;

/// How much room the title has between the controls beside it, as the last frame found it.
/// The room is what is left of the bar, which the title does not decide: it is measured as the
/// bar is drawn, and a bar that turns the verdict of [`Self::is_enough`] is drawn again.
#[derive(Clone, Default)]
pub struct TitleRoom(Rc<Cell<Option<Pixels>>>);

impl TitleRoom {
    /// Whether the room is enough to show the title in. It is until a frame says it is not.
    pub fn is_enough(&self) -> bool {
        self.is_enough_for(1)
    }

    /// Whether the room is enough for `parts` parts of the title side by side, each of which
    /// keeps the least width of its own: in less room the last ones are left out rather than
    /// every part cut down to an ellipsis. It is until a frame says it is not.
    pub fn is_enough_for(&self, parts: usize) -> bool {
        let parts = f32::from(u8::try_from(parts.max(1)).unwrap_or(u8::MAX));
        let least = parts * TITLE_LEAST + (parts - 1.0) * TITLE_GAP + 2.0 * TITLE_MARGIN;
        self.0.get().is_none_or(|room| room >= zoomed(least))
    }

    /// Takes note of the `room` a frame found, and says whether that changes what
    /// [`Self::is_enough_for`] says of one part or of two.
    fn measured(&self, room: Pixels) -> bool {
        let before = (self.is_enough_for(1), self.is_enough_for(2));
        self.0.set(Some(room));
        (self.is_enough_for(1), self.is_enough_for(2)) != before
    }
}

/// The row of the bar that names what the window shows: its parts, from [`title_part`] or
/// shrinkable elements of the caller's own, are centered in the room between the controls on
/// both sides, and give way to them. Where the parts do not all fit they shorten with an ellipsis,
/// so that the title never runs under a button. The caller leaves them out while
/// [`TitleRoom::is_enough`] says there is no room for them, and `redraw` is called when a frame
/// found that to have changed.
pub fn title_row(room: &TitleRoom, redraw: impl Fn(&mut App) + 'static) -> Div {
    let room = room.clone();
    div()
        .relative()
        .flex()
        .flex_row()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .gap(zoomed(TITLE_GAP))
        .px(zoomed(TITLE_MARGIN))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(zoomed(TITLE_SIZE))
        .child(probe(move |bounds, _, cx| {
            if room.measured(bounds.size.width) {
                redraw(cx);
            }
        }))
}

/// One piece of the [`title_row`], shortened with an ellipsis before it would take more room than
/// there is.
pub fn title_part(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .flex_shrink_1()
        .truncate()
        .child(text.into())
}

/// What every element placed in the title bar that reacts to the pointer needs.
pub trait TitleBarControl: InteractiveElement + Sized {
    /// Takes the pointer from the bar behind it: the area stops being a place to grab the
    /// window by, and a press on it is no start of a window move.
    #[must_use]
    fn in_title_bar(self) -> Self {
        self.occlude()
            .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _| {
                window.prevent_default();
            })
    }
}

impl<T: InteractiveElement> TitleBarControl for T {}

/// The room of the traffic lights of macOS at the left of the bar, before the zoom.
const LIGHTS_LEAD: f32 = 80.0;

/// How far the title of a window is set in from its left edge, before the zoom; on macOS the
/// room of the traffic lights.
const LEAD: f32 = if cfg!(target_os = "macos") {
    LIGHTS_LEAD
} else {
    12.0
};

/// Where the traffic lights of a window on macOS stand, from its top left corner: far enough from
/// the edge to sit with the corner of the window, and as far from the top as puts the lights in
/// the middle of the bar, which is [`HEIGHT`] tall, for lights that are 14 points tall. The bar
/// grows with the zoom and the lights do not, so they are in the middle at a zoom of one only.
const TRAFFIC_LIGHTS: (f32, f32) = (12.0, (HEIGHT - 14.0) / 2.0);

/// The window options for a window that draws [`TitleBar`] itself: the system draws no title
/// and the bar moves the window.
pub fn window_options() -> WindowOptions {
    let mut options = gpui_kit::component::TitleBar::window_options();
    if let Some(titlebar) = options.titlebar.as_mut() {
        let (x, y) = TRAFFIC_LIGHTS;
        titlebar.traffic_light_position = Some(gpui_kit::point(gpui_kit::px(x), gpui_kit::px(y)));
    }
    options
}

/// The bar across the top of a window, with what is put in it on the left and the controls of
/// the window on the right, which are left to the system on macOS.
#[derive(IntoElement)]
pub struct TitleBar {
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl TitleBar {
    /// A bar with nothing in it.
    pub fn new() -> Self {
        Self {
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }
}

impl Default for TitleBar {
    fn default() -> Self {
        Self::new()
    }
}

impl Styled for TitleBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for TitleBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// Whether a press on the bar may turn into a move of the window.
struct Grab {
    armed: bool,
}

impl Render for Grab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let client_drawn = matches!(window.window_decorations(), Decorations::Client { .. });
        let grab = window.use_state(cx, |_, _| Grab { armed: false });
        let radii = window_corner_radii(window, cx);
        let theme = cx.theme();
        let (fill, edge) = (theme.title_bar, theme.title_bar_border);
        div().flex_shrink_0().child(
            div()
                .id("title-bar")
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .h(height())
                .pl(zoomed(LEAD))
                .rounded_tl(radii.top_left)
                .rounded_tr(radii.top_right)
                .border_b_1()
                .border_color(edge)
                .bg(fill)
                .refine_style(&self.style)
                .when(cfg!(target_os = "linux"), |bar| {
                    bar.on_double_click(|_, window, _| window.zoom_window())
                })
                .when(cfg!(target_os = "macos"), |bar| {
                    bar.on_double_click(|_, window, _| window.titlebar_double_click())
                })
                .on_mouse_down_out(window.listener_for(&grab, |grab, _, _, _| grab.armed = false))
                // A control that took the press prevents the default, and its click must not
                // turn into a move of the window on the least motion.
                .on_mouse_down(
                    MouseButton::Left,
                    window.listener_for(&grab, |grab, _, window, cx| {
                        grab.armed = !window.default_prevented();
                        // The bar moves the window and starts no text selection: on Windows the
                        // move loop swallows the release, so a selection would follow the
                        // pointer afterwards.
                        GlobalState::suppress_text_selection(cx);
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    window.listener_for(&grab, |grab, _, _, _| grab.armed = false),
                )
                .on_mouse_move(window.listener_for(
                    &grab,
                    |grab, event: &MouseMoveEvent, window, cx| {
                        if event.pressed_button != Some(MouseButton::Left) {
                            grab.armed = false;
                        } else if grab.armed {
                            grab.armed = false;
                            TextSelection::end(window, cx);
                            cx.stop_active_drag(window);
                            window.start_window_move();
                        }
                    },
                ))
                .child(
                    div()
                        .id("bar")
                        .flex()
                        .flex_row()
                        .items_center()
                        .h_full()
                        .flex_1()
                        .flex_shrink_0()
                        .justify_between()
                        .window_control_area(WindowControlArea::Drag)
                        .when(cfg!(target_os = "linux") && client_drawn, |bar| {
                            // The window menu of the window manager, from a right click.
                            bar.child(div().absolute().top_0().left_0().size_full().on_mouse_down(
                                MouseButton::Right,
                                |event, window, _| window.show_window_menu(event.position),
                            ))
                        })
                        .children(self.children),
                )
                .child(WindowControls),
        )
    }
}

/// Which of the buttons of a window a [`Control`] is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Button {
    fn id(self) -> &'static str {
        match self {
            Self::Minimize => "minimize",
            Self::Maximize => "maximize",
            Self::Restore => "restore",
            Self::Close => "close",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Minimize => IconName::WindowMinimize,
            Self::Maximize => IconName::WindowMaximize,
            Self::Restore => IconName::WindowRestore,
            Self::Close => IconName::WindowClose,
        }
    }

    /// What the system answers to a click or a hover on the button, which on Windows is also
    /// what shows the layouts of snapped windows over the maximize button.
    fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::Maximize | Self::Restore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    /// Makes `control` act on a click, where the system does not answer for the button.
    #[cfg(target_os = "linux")]
    fn clicking(self, control: Stateful<Div>) -> Stateful<Div> {
        control
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                match self {
                    Self::Minimize => window.minimize_window(),
                    Self::Maximize | Self::Restore => window.zoom_window(),
                    Self::Close => window.remove_window(),
                }
            })
    }

    /// On Windows the system hit-tests the button through [`Self::area`] and acts on it, and
    /// on macOS the traffic lights are the system's.
    #[cfg(not(target_os = "linux"))]
    #[allow(clippy::unused_self)]
    fn clicking(self, control: Stateful<Div>) -> Stateful<Div> {
        control
    }
}

/// One button of the window, as wide as the title bar is tall.
#[derive(IntoElement)]
struct Control(Button);

impl RenderOnce for Control {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let button = self.0;
        let (hover_fill, press_fill, hover_text): (Hsla, Hsla, Hsla) = if button == Button::Close {
            (theme.danger, theme.danger_active, theme.danger_foreground)
        } else {
            (
                theme.secondary_hover,
                theme.secondary_active,
                theme.secondary_foreground,
            )
        };
        div()
            .id(button.id())
            .flex()
            .items_center()
            .justify_center()
            .w(height())
            .h_full()
            .flex_shrink_0()
            .text_color(theme.foreground)
            .hover(|style| style.bg(hover_fill).text_color(hover_text))
            .active(|style| style.bg(press_fill).text_color(hover_text))
            .when(cfg!(target_os = "windows"), |control| {
                control.window_control_area(button.area())
            })
            .map(|control| button.clicking(control))
            .child(Icon::new(button.icon()).small())
    }
}

/// Minimize, maximize or restore, and close, at the right end of the bar.
#[derive(IntoElement)]
struct WindowControls;

impl RenderOnce for WindowControls {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let row = div()
            .id("window-controls")
            .flex()
            .items_center()
            .h_full()
            .flex_shrink_0();
        if cfg!(target_os = "macos") {
            return row;
        }
        #[cfg(target_os = "linux")]
        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return row;
        }
        // The window manager says which buttons it can honor; closing is always offered.
        let supported = window.window_controls();
        row.when(supported.minimize, |row| {
            row.child(Control(Button::Minimize))
        })
        .when(supported.maximize, |row| {
            row.child(Control(if window.is_maximized() {
                Button::Restore
            } else {
                Button::Maximize
            }))
        })
        .child(Control(Button::Close))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn the_traffic_lights_stand_in_the_middle_of_the_bar_and_before_what_it_holds() {
        let position = window_options()
            .titlebar
            .and_then(|titlebar| titlebar.traffic_light_position)
            .expect("the lights are placed");
        assert_eq!(position.y, px((HEIGHT - 14.0) / 2.0));
        // Three lights of 14 points, a gap of 8 between them, and room to breathe after them.
        assert!(position.x.as_f32() + 3.0 * 14.0 + 2.0 * 8.0 + 8.0 < LIGHTS_LEAD);
    }

    // The sizes are far from the least room whatever the zoom, which other tests move.
    #[test]
    fn the_title_is_shown_until_a_frame_finds_no_room_for_it() {
        let room = TitleRoom::default();
        assert!(room.is_enough(), "nothing was measured yet");
        assert!(!room.measured(px(400.0)), "still enough");
        assert!(room.measured(px(8.0)), "a frame found it too narrow");
        assert!(!room.is_enough());
        assert!(
            !room.measured(px(2.0)),
            "narrower, but the verdict is the same"
        );
        assert!(room.measured(px(400.0)), "and room again");
        assert!(room.is_enough());
    }

    #[test]
    fn two_parts_need_the_room_of_two_and_the_last_is_left_out_before_both_are_cut_to_nothing() {
        let room = TitleRoom::default();
        assert!(room.is_enough_for(2), "nothing was measured yet");
        // Room for one part and a margin each side, but not for a second.
        assert!(room.measured(zoomed(TITLE_LEAST + 2.0 * TITLE_MARGIN + 2.0)));
        assert!(room.is_enough_for(1));
        assert!(!room.is_enough_for(2));
        assert!(!room.measured(zoomed(TITLE_LEAST + 2.0 * TITLE_MARGIN + 4.0)));
        assert!(room.measured(zoomed(2.0 * TITLE_LEAST + TITLE_GAP + 2.0 * TITLE_MARGIN)));
        assert!(room.is_enough_for(2));
        assert_eq!(room.is_enough_for(0), room.is_enough_for(1));
    }
}
