//! The page area of the tab: the window of the web view, laid over a
//! rectangle of this view, and what shows in its place while there is no
//! page to show.

use std::cell::Cell;
use std::rc::Rc;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, EntityId, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Rgba, Styled as _, Window, canvas, div, outline, px,
};
use vireo_ui::loading::{Spinner, after_delay};
use vireo_ui::occlusion;
use vireo_ui::zoom::zoomed;
use vireo_webview::device::{self, Frame, Size};
use vireo_webview::{Failure, Hole, Layout, Rect, WebView};

use super::{BrowserView, Status};

/// The space kept clear around a responsive frame, in pixels.
const MARGIN: f32 = 14.0;
/// The `WebView2` runtime's download page.
const RUNTIME_PAGE: &str = "https://developer.microsoft.com/microsoft-edge/webview2/";

/// The color a page shows before it has drawn anything: the editor's own.
pub(crate) fn background(cx: &App) -> Hsla {
    vireo_ui::color(cx.vireo_theme().colors.editor_background).into()
}

/// [`background`] as red, green and blue bytes.
pub(super) fn background_rgb(cx: &App) -> [u8; 3] {
    let color = Rgba::from(background(cx));
    // The values are in 0..=1 and rounded, so the casts cannot overflow.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(color.r), byte(color.g), byte(color.b)]
}

/// Where the page goes and what is drawn about it, as one frame knows it.
struct Host {
    webview: Rc<WebView>,
    /// Whether there is a page to show.
    visible: bool,
    frame: Option<Frame>,
    shrunk: Rc<Cell<f64>>,
    view: EntityId,
    border: Hsla,
}

/// A whole number of device pixels, which is what a window can be placed at.
#[allow(clippy::cast_possible_truncation)]
fn device_pixels(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

impl Host {
    /// Puts the page window over `bounds`, in the frame if there is one.
    fn place(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        let (origin_x, origin_y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (x, y, page_width, page_height, zoom) = match self.frame {
            Some(frame) => {
                let placed = device::place(
                    Size {
                        width: f64::from(width),
                        height: f64::from(height),
                    },
                    frame.size(),
                    f64::from(MARGIN),
                    frame.fit,
                );
                // The sizes are a few thousand at most, so they fit an `f32`.
                #[allow(clippy::cast_possible_truncation)]
                let narrow = |value: f64| value as f32;
                (
                    origin_x + narrow(placed.x),
                    origin_y + narrow(placed.y),
                    narrow(placed.size.width),
                    narrow(placed.size.height),
                    placed.zoom,
                )
            }
            None => (origin_x, origin_y, width, height, 1.0),
        };
        let holes = occlusion::take(window, cx)
            .into_iter()
            .map(|covered| {
                let (left, top) = (
                    f32::from(covered.bounds.origin.x),
                    f32::from(covered.bounds.origin.y),
                );
                Hole {
                    rect: Rect {
                        x: device_pixels(left, scale),
                        y: device_pixels(top, scale),
                        width: device_pixels(f32::from(covered.bounds.size.width), scale),
                        height: device_pixels(f32::from(covered.bounds.size.height), scale),
                    },
                }
            })
            .collect();
        self.webview.set_layout(&Layout {
            bounds: Rect {
                x: device_pixels(x, scale),
                y: device_pixels(y, scale),
                width: device_pixels(page_width, scale),
                height: device_pixels(page_height, scale),
            },
            visible: self.visible,
            zoom,
            dpi: f64::from(scale),
            holes,
        });
        if self.frame.is_some() && self.visible {
            let frame = Bounds::new(
                vireo_ui::gpui::point(px(x - 1.0), px(y - 1.0)),
                vireo_ui::gpui::size(px(page_width + 2.0), px(page_height + 2.0)),
            );
            window.paint_quad(outline(frame, self.border, BorderStyle::Solid));
        }
        if (self.shrunk.replace(zoom) - zoom).abs() > 1e-3 {
            cx.notify(self.view);
        }
    }
}

impl BrowserView {
    /// The area below the bars: the page, or what stands in for it.
    pub(super) fn render_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let showing = self.status == Status::Ready && !self.url.is_empty();
        let host = Host {
            webview: self.webview.clone(),
            visible: showing,
            frame: self.frame,
            shrunk: self.shrunk.clone(),
            view: cx.entity_id(),
            border: theme.border,
        };
        let desk = if self.frame.is_some() {
            vireo_ui::color(cx.vireo_theme().colors.sidebar_background).into()
        } else {
            background(cx)
        };
        div()
            .id("browser-page")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(desk)
            .when(!showing, |el| el.child(self.render_standin(cx)))
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |_, bounds, window, cx| host.place(bounds, window, cx),
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }

    /// What is shown where the page will be: a note that the web view is
    /// starting, missing or gone, or the invitation of a new tab.
    fn render_standin(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let note = |icon: Lucide, title: &str, detail: &str| {
            v_flex()
                .gap(zoomed(6.0))
                .items_center()
                .max_w(zoomed(360.0))
                .child(
                    Icon::new(icon)
                        .size(zoomed(28.0))
                        .text_color(theme.muted_foreground.opacity(0.6)),
                )
                .child(
                    div()
                        .text_size(zoomed(14.0))
                        .text_color(theme.foreground)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_size(zoomed(12.0))
                        .text_color(theme.muted_foreground)
                        .text_center()
                        .child(detail.to_owned()),
                )
        };
        let content = match &self.status {
            Status::Starting if !self.url.is_empty() => {
                after_delay(
                    v_flex().items_center().child(Spinner::new().size(18.0)),
                    "browser-starting",
                )
                .into_any_element()
            }
            Status::Failed(Failure::RuntimeMissing) => note(
                Lucide::TriangleAlert,
                "The web view is not installed",
                "The browser tab needs the Microsoft Edge WebView2 runtime, which comes with Windows 11 and Edge.",
            )
            .child(
                Button::new("browser-install", "Get WebView2")
                    .kind(ButtonKind::Secondary)
                    .size(FieldSize::Small)
                    .icon(Lucide::ExternalLink)
                    .on_click(|_, _, cx| cx.open_url(RUNTIME_PAGE)),
            )
            .into_any_element(),
            Status::Failed(Failure::Unsupported) => note(
                Lucide::Globe,
                "The browser is not available here",
                "This platform has no web view yet. Addresses open in the system's browser instead.",
            )
            .into_any_element(),
            Status::Failed(Failure::Other(reason)) => {
                note(Lucide::TriangleAlert, "The web view did not start", reason)
                    .into_any_element()
            }
            Status::Crashed => note(
                Lucide::TriangleAlert,
                "This page stopped working",
                "The process that draws it ended. Reloading starts it again.",
            )
            .child(
                Button::new("browser-recover", "Reload")
                    .kind(ButtonKind::Secondary)
                    .size(FieldSize::Small)
                    .icon(Lucide::RefreshCw)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status = Status::Ready;
                        this.reload(cx);
                    })),
            )
            .into_any_element(),
            Status::Starting | Status::Ready => note(
                Lucide::Globe,
                "Where to?",
                "Type an address or a search above. Servers started in the terminal are offered to you.",
            )
            .into_any_element(),
        };
        h_flex()
            .absolute()
            .size_full()
            .items_center()
            .justify_center()
            .child(content)
            .into_any_element()
    }
}
