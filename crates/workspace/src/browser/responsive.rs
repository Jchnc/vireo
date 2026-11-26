//! Responsive mode: the bar that picks the device and its size, the ruler of
//! breakpoints over the frame, and the grips that resize the frame by hand.

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, WindowExt as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, CursorStyle, Div, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Pixels,
    Point, Stateful, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::zoomed;
use vireo_webview::device::{
    self, DENSITIES, Drag, Frame, Grip, Kind, PRESETS, Saved, Screen, density_text, size_text,
};

use super::page::{MARGIN, placement};
use super::{BrowserEvent, BrowserView};

/// Height of the bar.
const HEIGHT: f32 = 34.0;
/// Height of the ruler of breakpoints.
const RULER: f32 = 22.0;
/// Width of the boxes for the width and the height of a custom size.
const SIDE_WIDTH: f32 = 56.0;
/// The same in a page area so narrow that the bar has no room to spare.
const SIDE_WIDTH_TINY: f32 = 46.0;
/// The width of the page area under which the bar drops what it can do without.
const COMPACT: f32 = 640.0;
/// The width of the page area under which the pickers keep only their icons and values.
const TINY: f32 = 440.0;
/// How far from the edge of the page area a breakpoint's tick may be.
const RULER_ROOM: f32 = 24.0;
/// The width of a tick's hit area on the ruler.
const TICK_WIDTH: f32 = 40.0;

/// The icon of a kind of device.
fn icon(kind: Kind) -> Lucide {
    match kind {
        Kind::Phone => Lucide::Smartphone,
        Kind::Tablet => Lucide::Tablet,
        Kind::Laptop => Lucide::Laptop,
    }
}

/// The menu name of a kind of device.
fn heading(kind: Kind) -> &'static str {
    match kind {
        Kind::Phone => "Phones",
        Kind::Tablet => "Tablets",
        Kind::Laptop => "Laptops and desktops",
    }
}

/// The pointer shown over a grip and while it is held.
fn cursor_of(grip: Grip) -> CursorStyle {
    match grip {
        Grip::Right => CursorStyle::ResizeLeftRight,
        Grip::Bottom => CursorStyle::ResizeUpDown,
        Grip::Corner => CursorStyle::ResizeUpLeftDownRight,
    }
}

/// What a picker shows when it is shut: an icon, a label and an arrow.
fn trigger(
    id: &'static str,
    leading: Option<Lucide>,
    label: String,
    theme: &Theme,
) -> impl IntoElement {
    let (muted, hover) = (theme.muted_foreground, theme.list_hover);
    h_flex()
        .id(id)
        .h(zoomed(24.0))
        .px(zoomed(8.0))
        .gap(zoomed(6.0))
        .items_center()
        .flex_none()
        .rounded(zoomed(6.0))
        .cursor_pointer()
        .text_size(zoomed(12.0))
        .text_color(theme.foreground)
        .hover(move |style| style.bg(hover))
        .when_some(leading, |el, leading| {
            el.child(Icon::new(leading).size(zoomed(13.0)).text_color(muted))
        })
        .when(!label.is_empty(), |el| el.child(label))
        .child(
            Icon::new(Lucide::ChevronDown)
                .size(zoomed(11.0))
                .text_color(muted),
        )
}

impl BrowserView {
    /// Shows the page in `frame` held as it is now, whatever the screen is.
    fn set_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            self.apply_frame(Some(Frame { screen, ..frame }), cx);
        }
    }

    fn set_density(&mut self, scale: Option<f64>, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            self.apply_frame(Some(frame.with_scale(scale)), cx);
        }
    }

    fn set_fit(&mut self, fit: bool, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            self.apply_frame(Some(frame.with_fit(fit)), cx);
        }
    }

    /// Makes the frame as wide as `width`, which is what a click on a breakpoint does.
    fn snap_width(&mut self, width: u32, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            let height = frame.size().1;
            self.apply_frame(Some(frame.resized(width, height)), cx);
        }
    }

    /// Starts asking for a name for the frame's size, to keep it as a device.
    pub(super) fn begin_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            return;
        };
        let suggestion = frame
            .screen
            .name
            .as_deref()
            .map_or_else(|| size_text(frame.size()), str::to_owned);
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Name this device");
            state.set_value(suggestion, window, cx);
            state
        });
        let events = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let name = input.read(cx).value().to_string();
                    this.save_device(&name, window, cx);
                }
            },
        );
        let handle = input.focus_handle(cx);
        window.focus(&handle, cx);
        input.update(cx, |state, cx| state.select_all(window, cx));
        self.naming = Some((input, events));
        cx.notify();
    }

    /// Stops asking for a name.
    pub(super) fn cancel_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.naming.take().is_some() {
            window.focus(&self.page_focus, cx);
            cx.notify();
        }
    }

    /// Keeps the frame's screen as a device called `name`, which the settings file records.
    fn save_device(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.frame.clone() else {
            return;
        };
        let device = Saved::of(name, &frame);
        match device::with_saved(&self.devices, device.clone()) {
            Some(devices) => {
                self.devices.clone_from(&devices);
                cx.emit(BrowserEvent::Devices(devices));
                self.apply_frame(
                    Some(Frame {
                        screen: device.screen(),
                        ..frame
                    }),
                    cx,
                );
                self.cancel_naming(window, cx);
            }
            None => window.push_notification(
                Toast::warning(
                    "Give it a name, and keep the sides between 120 and 4000 pixels. At most 24 devices are kept.",
                )
                .title("This device cannot be saved"),
                cx,
            ),
        }
    }

    /// Takes the saved device called `name` off the list.
    fn forget_device(&mut self, name: &str, cx: &mut Context<Self>) {
        self.devices = device::without_saved(&self.devices, name);
        cx.emit(BrowserEvent::Devices(self.devices.clone()));
        cx.notify();
    }

    /// Starts resizing the frame by `grip`, from where the pointer is.
    fn begin_drag(&mut self, grip: Grip, from: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(frame) = &self.frame {
            self.drag = Some(Drag {
                grip,
                start: frame.size(),
                from: (f64::from(f32::from(from.x)), f64::from(f32::from(from.y))),
                zoom: self.paint.shrunk.get(),
            });
            cx.notify();
        }
    }

    /// Sizes the frame for the pointer being at `at` in the drag that is under way.
    fn drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (Some(drag), Some(frame)) = (self.drag, self.frame.clone()) else {
            return;
        };
        let to = (f64::from(f32::from(at.x)), f64::from(f32::from(at.y)));
        let (width, height) = drag.size(to, true);
        if (width, height) != frame.size() {
            self.apply_frame(Some(frame.resized(width, height)), cx);
        }
    }

    fn device_menu(&self, tiny: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let Some(frame) = &self.frame else {
            return div().into_any_element();
        };
        let current = frame.screen.name.clone();
        let (label, leading) = match &current {
            Some(name) => (
                name.to_string(),
                PRESETS
                    .iter()
                    .find(|device| device.name == &**name)
                    .map_or(Lucide::Bookmark, |device| icon(device.kind)),
            ),
            None => ("Responsive".to_owned(), Lucide::Ruler),
        };
        let saved = self.devices.clone();
        let label = if tiny { String::new() } else { label };
        div()
            .id("browser-device")
            .child(trigger(
                "browser-device-trigger",
                Some(leading),
                label,
                &theme,
            ))
            .dropdown_menu(move |_, _| {
                let mut menu = Menu::new().item(
                    MenuItem::new("Responsive")
                        .icon(Lucide::Ruler)
                        .checked(current.is_none())
                        .on_view(&this, |this, _, cx| {
                            if let Some(frame) = this.frame.clone() {
                                let (width, height) = frame.size();
                                this.apply_frame(Some(frame.resized(width, height)), cx);
                            }
                        }),
                );
                for kind in [Kind::Phone, Kind::Tablet, Kind::Laptop] {
                    menu = menu.header(heading(kind));
                    for device in PRESETS.iter().filter(|device| device.kind == kind) {
                        let device = *device;
                        menu = menu.item(
                            MenuItem::new(format!(
                                "{} \u{b7} {} \u{d7} {}",
                                device.name, device.width, device.height
                            ))
                            .icon(icon(kind))
                            .checked(current.as_deref() == Some(device.name))
                            .on_view(&this, move |this, _, cx| {
                                this.set_screen(Screen::from(device), cx);
                            }),
                        );
                    }
                }
                if !saved.is_empty() {
                    menu = menu.header("Saved");
                    for device in &saved {
                        let screen = device.screen();
                        menu = menu.item(
                            MenuItem::new(format!(
                                "{} \u{b7} {} \u{d7} {}",
                                device.name, device.width, device.height
                            ))
                            .icon(Lucide::Bookmark)
                            .checked(current.as_deref() == Some(device.name.as_str()))
                            .on_view(&this, move |this, _, cx| {
                                this.set_screen(screen.clone(), cx);
                            }),
                        );
                    }
                }
                menu = menu.separator().item(
                    MenuItem::new("Save This Size as a Device\u{2026}")
                        .icon(Lucide::Plus)
                        .on_view(&this, Self::begin_naming),
                );
                if !saved.is_empty() {
                    let (names, forget) = (saved.clone(), this.clone());
                    menu = menu.item(
                        MenuItem::submenu("Remove a Saved Device", move |mut menu| {
                            for device in &names {
                                let name = device.name.clone();
                                menu = menu.item(
                                    MenuItem::new(device.name.clone())
                                        .icon(Lucide::Trash)
                                        .on_view(&forget, move |this, _, cx| {
                                            this.forget_device(&name, cx);
                                        }),
                                );
                            }
                            menu
                        })
                        .icon(Lucide::Trash),
                    );
                }
                menu
            })
            .into_any_element()
    }

    fn density_menu(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let current = self.frame.as_ref().and_then(|frame| frame.screen.scale);
        let label = if compact {
            density_text(current)
        } else {
            format!("DPR {}", density_text(current))
        };
        div()
            .id("browser-density")
            .child(trigger("browser-density-trigger", None, label, &theme))
            .dropdown_menu(move |_, _| {
                let mut menu = Menu::new().item(
                    MenuItem::new("Auto, as this screen")
                        .checked(current.is_none())
                        .on_view(&this, |this, _, cx| this.set_density(None, cx)),
                );
                for scale in DENSITIES {
                    let scale = *scale;
                    menu = menu.item(
                        MenuItem::new(density_text(Some(scale)))
                            .checked(current == Some(scale))
                            .on_view(&this, move |this, _, cx| {
                                this.set_density(Some(scale), cx);
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    fn fit_menu(
        fit: bool,
        zoom: f64,
        (compact, tiny): (bool, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let label = match (fit, compact, tiny) {
            (_, _, true) => String::new(),
            (true, false, _) if zoom < 0.995 => format!("Fit \u{b7} {}%", (zoom * 100.0).round()),
            (true, _, _) => "Fit".to_owned(),
            (false, _, _) => "100%".to_owned(),
        };
        div()
            .id("browser-fit")
            .child(trigger(
                "browser-fit-trigger",
                Some(Lucide::Scaling),
                label,
                &theme,
            ))
            .dropdown_menu(move |_, _| {
                Menu::new()
                    .item(
                        MenuItem::new("Zoom to Fit")
                            .icon(Lucide::Scaling)
                            .checked(fit)
                            .on_view(&this, |this, _, cx| this.set_fit(true, cx)),
                    )
                    .item(
                        MenuItem::new("Actual Size, 100%")
                            .icon(Lucide::Maximize)
                            .checked(!fit)
                            .on_view(&this, |this, _, cx| this.set_fit(false, cx)),
                    )
            })
            .into_any_element()
    }

    /// The bar under the address bar: the device, its size, density and zoom, and the readout.
    pub(super) fn render_responsive_bar(
        &self,
        frame: &Frame,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let width = self.paint.space.get().0;
        let (wide, tiny) = (width >= COMPACT, width > 0.0 && width < TINY);
        let zoom = self.paint.shrunk.get();
        let bar = h_flex()
            .id("browser-responsive-bar")
            .flex_none()
            .w_full()
            .h(zoomed(HEIGHT))
            .px(zoomed(10.0))
            .gap(zoomed(4.0))
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(vireo_ui::color(
                cx.vireo_theme().colors.tab_inactive_background,
            ));
        if let Some((input, _)) = &self.naming {
            return Self::render_naming(bar, input, cx);
        }
        let side = |id: &'static str, input| {
            TextField::new(id, input)
                .size(FieldSize::Small)
                .align_end(true)
                .flex_none()
                .w(zoomed(if tiny { SIDE_WIDTH_TINY } else { SIDE_WIDTH }))
        };
        let dragging = self.drag.is_some();
        let readout = format!(
            "{}{}",
            size_text(frame.size()),
            if zoom < 0.995 {
                format!(" \u{b7} {}%", (zoom * 100.0).round())
            } else {
                String::new()
            }
        );
        bar.child(self.device_menu(tiny, cx))
            .child(side("browser-width", &self.width))
            .child(
                div()
                    .text_size(zoomed(12.0))
                    .text_color(theme.muted_foreground)
                    .child("\u{d7}"),
            )
            .child(side("browser-height", &self.height))
            .child(self.density_menu(!wide, cx))
            .child(
                IconButton::new("browser-rotate", Lucide::RotateCw)
                    .size(FieldSize::Small)
                    .tooltip("Rotate")
                    .on_click(cx.listener(|this, _, _, cx| this.rotate(cx))),
            )
            .child(div().flex_1())
            .when(wide || dragging, |bar| {
                bar.child(
                    div()
                        .flex_none()
                        .px(zoomed(6.0))
                        .text_size(zoomed(11.5))
                        .text_color(if dragging {
                            theme.ring
                        } else {
                            theme.muted_foreground
                        })
                        .child(readout),
                )
            })
            .child(Self::fit_menu(frame.fit, zoom, (!wide, tiny), cx))
            .into_any_element()
    }

    /// The bar while it asks for the name of the device to keep.
    fn render_naming(
        bar: Stateful<Div>,
        input: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        bar.child(
            Icon::new(Lucide::Bookmark)
                .size(zoomed(13.0))
                .text_color(theme.muted_foreground),
        )
        .child(
            TextField::new("browser-device-name", input)
                .size(FieldSize::Small)
                .flex_1()
                .max_w(zoomed(280.0)),
        )
        .child(
            IconButton::new("browser-device-save", Lucide::Check)
                .size(FieldSize::Small)
                .tooltip("Save Device")
                .on_click(cx.listener(|this, _, window, cx| {
                    if let Some((input, _)) = &this.naming {
                        let name = input.read(cx).value().to_string();
                        this.save_device(&name, window, cx);
                    }
                })),
        )
        .child(
            IconButton::new("browser-device-cancel", Lucide::X)
                .size(FieldSize::Small)
                .tooltip("Cancel")
                .shortcut("Esc")
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.cancel_naming(window, cx));
                }),
        )
        .into_any_element()
    }

    /// The strip of breakpoints over the frame: a tick where the frame's right edge would be
    /// at each, which a click snaps the frame's width to.
    pub(super) fn render_ruler(&self, frame: &Frame, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let desk = vireo_ui::color(cx.vireo_theme().colors.sidebar_background);
        let (space, zoom) = (self.paint.space.get(), self.paint.shrunk.get());
        let ticks = device::ticks(f64::from(space.0), zoom, f64::from(RULER_ROOM));
        let width = frame.size().0;
        let (muted, ring, foreground) = (theme.muted_foreground, theme.ring, theme.foreground);
        div()
            .id("browser-ruler")
            .relative()
            .flex_none()
            .w_full()
            .h(zoomed(RULER))
            .bg(desk)
            .children(ticks.into_iter().map(|tick| {
                let active = tick.width == width;
                let color = if active { ring } else { muted };
                // Pixels of the page area, which the ticks are measured in.
                #[allow(clippy::cast_possible_truncation)]
                let left = tick.x as f32 - TICK_WIDTH / 2.0;
                div()
                    .id(("browser-breakpoint", tick.width as usize))
                    .absolute()
                    .top_0()
                    .left(px(left))
                    .w(px(TICK_WIDTH))
                    .h_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_end()
                    .cursor_pointer()
                    .text_size(zoomed(10.0))
                    .text_color(color)
                    .hover(move |style| style.text_color(foreground))
                    .child(tick.width.to_string())
                    .child(div().w(px(1.0)).h(zoomed(5.0)).bg(color))
                    .on_click(cx.listener(move |this, _, _, cx| this.snap_width(tick.width, cx)))
            }))
            .into_any_element()
    }

    /// One grip: a small mark in the margin, in `rect` (left, top, width, height) of the page
    /// area, that starts a drag when the pointer goes down on it.
    fn grip_handle(
        kind: Grip,
        (left, top, width, height): (f32, f32, f32, f32),
        active: bool,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = match kind {
            Grip::Right => "browser-grip-right",
            Grip::Bottom => "browser-grip-bottom",
            Grip::Corner => "browser-grip-corner",
        };
        let hover = theme.ring;
        let line = if active {
            hover
        } else {
            theme.muted_foreground.opacity(0.55)
        };
        let (pill_w, pill_h) = match kind {
            Grip::Right => (3.0, 28.0),
            Grip::Bottom => (28.0, 3.0),
            Grip::Corner => (7.0, 7.0),
        };
        div()
            .id(id)
            .group(id)
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .cursor(cursor_of(kind))
            .child(
                div()
                    .w(px(pill_w))
                    .h(px(pill_h))
                    .rounded(px(2.0))
                    .bg(line)
                    .group_hover(id, move |style| style.bg(hover)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_drag(kind, event.position, cx);
                }),
            )
            .into_any_element()
    }

    /// The three grips around the frame, which resize it, and what follows the pointer while
    /// one is held.
    pub(super) fn render_grips(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(frame) = &self.frame else {
            return div().into_any_element();
        };
        let placed = placement(frame, self.paint.space.get());
        let theme = cx.theme().clone();
        // Pixels of the page area.
        #[allow(clippy::cast_possible_truncation)]
        let (x, y, width, height) = (
            placed.x as f32,
            placed.y as f32,
            placed.size.width as f32,
            placed.size.height as f32,
        );
        let held = self.drag.map(|drag| drag.grip);
        let edge = MARGIN - 2.0;
        let cursor = held.map(cursor_of);
        let mut grips = Vec::new();
        for (kind, rect) in [
            (Grip::Right, (x + width + 1.0, y, edge, height)),
            (Grip::Bottom, (x, y + height + 1.0, width, edge)),
            (
                Grip::Corner,
                (x + width + 1.0, y + height + 1.0, edge, edge),
            ),
        ] {
            grips.push(Self::grip_handle(
                kind,
                rect,
                held == Some(kind),
                &theme,
                cx,
            ));
        }
        div()
            .absolute()
            .size_full()
            .top_0()
            .left_0()
            .children(grips)
            .when_some(cursor, |el, cursor| {
                // The pointer leaves the grip as it drags, and this keeps its shape and
                // follows it until the button is up.
                el.child(vireo_ui::follow_pointer(
                    cx.entity().downgrade(),
                    |this, at, _, cx| this.drag_to(at, cx),
                    |this, cx| {
                        this.drag = None;
                        cx.notify();
                    },
                ))
                .child(div().absolute().size_full().top_0().left_0().cursor(cursor))
            })
            .into_any_element()
    }
}
