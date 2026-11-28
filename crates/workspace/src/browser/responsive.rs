//! Responsive mode: the bar that picks the device, its size, its density and the zoom of the
//! frame, and what the bar's choices do to the frame.

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldFrame, FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::input::{InputEvent, InputState};
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, WindowExt as _, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, AppContext as _, Context, Div, Entity, Focusable as _, InteractiveElement as _,
    IntoElement, ParentElement as _, Stateful, Styled as _, Window, div, px,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::toast::Toast;
use vireo_ui::zoom::{crisp, zoomed};
use vireo_webview::device::{
    self, DENSITIES, Frame, Kind, PRESETS, Saved, Screen, density_text, size_text,
};

use super::{BrowserEvent, BrowserView};

/// Height of the bar.
const HEIGHT: f32 = 36.0;
/// Width of the box for the width or the height of a custom size, and the same in a page area so
/// narrow that the bar has no room to spare.
const SIDE_WIDTH: f32 = 46.0;
const SIDE_WIDTH_TINY: f32 = 40.0;
/// The width of the page area under which the bar drops what it can do without.
const COMPACT: f32 = 640.0;
/// The width of the page area under which the pickers keep only their icons and values.
const TINY: f32 = 440.0;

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

/// What a picker shows when it is shut: an icon, a name in muted type, a value and an arrow.
fn trigger(
    id: &'static str,
    leading: Option<Lucide>,
    (name, value): (&'static str, String),
    theme: &Theme,
) -> impl IntoElement {
    let (muted, hover) = (theme.muted_foreground, theme.list_hover);
    h_flex()
        .id(id)
        .h(zoomed(24.0))
        .px(zoomed(7.0))
        .gap(zoomed(5.0))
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
        .when(!name.is_empty(), |el| {
            el.child(div().text_color(muted).child(name))
        })
        .when(!value.is_empty(), |el| el.child(value))
        .child(
            Icon::new(Lucide::ChevronDown)
                .size(zoomed(10.0))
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

    /// Turns the touch of the device on or off.
    fn toggle_touch(&mut self, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame.clone() {
            let touch = !frame.screen.touch;
            self.apply_frame(Some(frame.with_touch(touch)), cx);
        }
    }

    /// Shows or hides the bands of breakpoints over the ruler.
    fn toggle_bands(&mut self, cx: &mut Context<Self>) {
        self.show_bands = !self.show_bands;
        cx.notify();
    }

    /// Makes the frame as wide as `width`, which is what a click on a breakpoint does.
    pub(super) fn snap_width(&mut self, width: u32, cx: &mut Context<Self>) {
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
                ("", label),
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
        let name = if compact { "" } else { "DPR" };
        div()
            .id("browser-density")
            .child(trigger(
                "browser-density-trigger",
                None,
                (name, density_text(current)),
                &theme,
            ))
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

    /// The picker of the zoom, which also holds the switch of the breakpoints.
    fn zoom_menu(
        &self,
        frame: &Frame,
        zoom: f64,
        tiny: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let (fit, bands) = (frame.fit, self.show_bands);
        let value = match (frame.fit, zoom < 0.995) {
            (true, true) => format!("{}%", (zoom * 100.0).round()),
            (true, false) => "Fit".to_owned(),
            (false, _) => "100%".to_owned(),
        };
        div()
            .id("browser-fit")
            .child(trigger(
                "browser-fit-trigger",
                Some(Lucide::Scaling),
                ("", if tiny { String::new() } else { value }),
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
                    .separator()
                    .item(
                        MenuItem::new("Show Breakpoints")
                            .icon(Lucide::Ruler)
                            .checked(bands)
                            .on_view(&this, |this, _, cx| this.toggle_bands(cx)),
                    )
            })
            .into_any_element()
    }

    /// The size of the frame as one control: the two sides, which can be typed over, with a
    /// cross between them. While a drag is under way it shows the size as text, which is
    /// the size the drag has made at each step, since the boxes would lag behind it.
    fn size_control(&self, frame: &Frame, tiny: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let side = if tiny { SIDE_WIDTH_TINY } else { SIDE_WIDTH };
        let (width, height) = frame.size();
        let muted = theme.muted_foreground;
        let cross = move || {
            div()
                .flex_none()
                .text_size(zoomed(11.0))
                .text_color(muted)
                .child("\u{d7}")
        };
        let boxed = |id: &'static str, input, end: bool| {
            TextField::new(id, input)
                .size(FieldSize::Small)
                .bare(true)
                .align_end(end)
                .flex_none()
                .w(zoomed(side))
        };
        let shown = |value: u32, end: bool| {
            let shown = div()
                .w(zoomed(side))
                .px(zoomed(FieldSize::Small.inset()))
                .child(value.to_string());
            if end { shown.text_right() } else { shown }
        };
        FieldFrame::new("browser-size")
            .size(FieldSize::Small)
            .quiet(true)
            .flex_none()
            .w(zoomed(2.0 * side + 10.0))
            .when(self.drag.is_some(), |field| {
                field
                    .child(shown(width, true))
                    .child(cross())
                    .child(shown(height, false))
            })
            .when(self.drag.is_none(), |field| {
                field
                    .child(boxed("browser-width", &self.width, true))
                    .child(cross())
                    .child(boxed("browser-height", &self.height, false))
            })
            .into_any_element()
    }

    /// The bar under the address bar: the device, its size, density and zoom, rotating it and its
    /// touch.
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
            .h(crisp(HEIGHT))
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
        bar.child(self.device_menu(tiny, cx))
            .child(
                div()
                    .flex_none()
                    .w(px(1.0))
                    .h(zoomed(14.0))
                    .mx(zoomed(4.0))
                    .bg(theme.border),
            )
            .child(self.size_control(frame, tiny, cx))
            .child(self.density_menu(!wide, cx))
            .child(div().flex_1())
            .child(
                IconButton::new("browser-rotate", Lucide::RotateCcwSquare)
                    .size(FieldSize::Small)
                    .tooltip("Rotate")
                    .on_click(cx.listener(|this, _, _, cx| this.rotate(cx))),
            )
            .child(
                IconButton::new("browser-touch", Lucide::Pointer)
                    .size(FieldSize::Small)
                    .tooltip("Touch Emulation")
                    .toggled(frame.screen.touch)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_touch(cx))),
            )
            .child(self.zoom_menu(frame, zoom, tiny, cx))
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
}
