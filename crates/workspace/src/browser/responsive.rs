//! The bar of responsive mode: which device the page is shown on, its size,
//! turning it, and fitting it to the space.

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{FieldSize, IconButton, TextField};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, Theme, h_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div,
};
use vireo_ui::menu::{DropdownMenuExt as _, Menu, MenuItem};
use vireo_ui::zoom::zoomed;
use vireo_webview::device::{Device, Frame, Kind, PRESETS, Screen};

use super::BrowserView;

/// Height of the bar.
const HEIGHT: f32 = 32.0;
/// Width of the boxes for the width and the height of a custom size.
const SIDE_WIDTH: f32 = 64.0;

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

/// What the device picker shows when it is shut: the device, and an arrow.
fn device_trigger(name: &'static str, kind_icon: Lucide, theme: &Theme) -> impl IntoElement {
    let (muted, hover) = (theme.muted_foreground, theme.list_hover);
    h_flex()
        .id("browser-device-trigger")
        .h(zoomed(24.0))
        .px(zoomed(8.0))
        .gap(zoomed(6.0))
        .items_center()
        .rounded(zoomed(6.0))
        .cursor_pointer()
        .text_size(zoomed(12.0))
        .text_color(theme.foreground)
        .hover(move |style| style.bg(hover))
        .child(Icon::new(kind_icon).size(zoomed(13.0)).text_color(muted))
        .child(name)
        .child(
            Icon::new(Lucide::ChevronDown)
                .size(zoomed(11.0))
                .text_color(muted),
        )
}

impl BrowserView {
    /// Shows the page on `device`, held as it is now.
    fn pick_device(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        let Some(frame) = self.frame else {
            return;
        };
        self.set_frame(
            Some(Frame {
                screen: Screen::from(device),
                ..frame
            }),
            window,
            cx,
        );
    }

    fn toggle_fit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(frame) = self.frame {
            self.set_frame(
                Some(Frame {
                    fit: !frame.fit,
                    ..frame
                }),
                window,
                cx,
            );
        }
    }

    pub(super) fn render_responsive_bar(&self, frame: Frame, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let this = cx.entity().downgrade();
        let name = frame.screen.name.unwrap_or("Custom size");
        let current = frame.screen.name;
        let kind_icon = PRESETS
            .iter()
            .find(|device| Some(device.name) == current)
            .map_or(Lucide::Ruler, |device| icon(device.kind));
        let picker = div()
            .id("browser-device")
            .child(device_trigger(name, kind_icon, &theme))
            .dropdown_menu(move |_, _| {
                let mut menu = Menu::new();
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
                            .checked(current == Some(device.name))
                            .on_view(
                                &this,
                                move |this, window, cx| {
                                    this.pick_device(device, window, cx);
                                },
                            ),
                        );
                    }
                }
                menu
            });
        let side = |id: &'static str, input| {
            TextField::new(id, input)
                .size(FieldSize::Small)
                .align_end(true)
                .w(zoomed(SIDE_WIDTH))
        };
        let zoom = self.shrunk.get();
        h_flex()
            .id("browser-responsive-bar")
            .flex_none()
            .w_full()
            .h(zoomed(HEIGHT))
            .px(zoomed(10.0))
            .gap(zoomed(6.0))
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .bg(vireo_ui::color(
                cx.vireo_theme().colors.tab_inactive_background,
            ))
            .child(picker)
            .child(side("browser-width", &self.width))
            .child(div().text_color(theme.muted_foreground).child("\u{d7}"))
            .child(side("browser-height", &self.height))
            .child(
                IconButton::new("browser-rotate", Lucide::RotateCw)
                    .size(FieldSize::Small)
                    .tooltip("Rotate")
                    .on_click(cx.listener(|this, _, window, cx| this.rotate(window, cx))),
            )
            .child(
                IconButton::new("browser-fit", Lucide::Scaling)
                    .size(FieldSize::Small)
                    .tooltip("Zoom to fit")
                    .toggled(frame.fit)
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_fit(window, cx))),
            )
            .when(zoom < 0.995, |bar| {
                bar.child(
                    div()
                        .text_size(zoomed(11.5))
                        .text_color(theme.muted_foreground)
                        .child(format!("{}%", (zoom * 100.0).round())),
                )
            })
            .into_any_element()
    }
}
