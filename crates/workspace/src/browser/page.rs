//! The page area of the tab: the window of the web view, laid over a
//! rectangle of this view, and what shows in its place while there is no
//! page to show or while something covers it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use vireo_ui::ActiveVireoTheme as _;
use vireo_ui::form::{Button, ButtonKind, FieldSize};
use vireo_ui::gpui::assets::IconName as Lucide;
use vireo_ui::gpui::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use vireo_ui::gpui::prelude::FluentBuilder as _;
use vireo_ui::gpui::{
    AnyElement, App, BorderStyle, Bounds, Context, EntityId, Hsla, Image, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Pixels, Rgba, Styled as _, StyledImage as _,
    Window, canvas, div, img, outline, px,
};
use vireo_ui::loading::{Spinner, after_delay};
use vireo_ui::occlusion;
use vireo_ui::zoom::zoomed;
use vireo_webview::device::{self, Frame, Placement, Size};
use vireo_webview::{Failure, Hole, Layout, RUNTIME, Rect, WebView};

use super::ruler::{Bands, Numbers};
use super::{BrowserView, Status};

/// The space kept clear around a responsive frame, in pixels at a zoom of one, where its grips
/// are.
const MARGIN: f32 = 16.0;

/// The color a page shows before it has drawn anything: the editor's own.
pub(crate) fn background(cx: &App) -> Hsla {
    vireo_ui::color(cx.vireo_theme().colors.editor_background).into()
}

/// [`background`] as red, green and blue bytes.
pub(crate) fn background_rgb(cx: &App) -> [u8; 3] {
    let color = Rgba::from(background(cx));
    // The values are in 0..=1 and rounded, so the casts cannot overflow.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(color.r), byte(color.g), byte(color.b)]
}

/// What the page is while the interface draws something over all of it, as a dialog does.
///
/// A window of the operating system cannot be dimmed, so the page is photographed first and
/// the picture is drawn in its place, under the dimming, while the dialog is open.
#[derive(Default)]
pub(super) enum Shadow {
    /// Nothing covers the page.
    #[default]
    Clear,
    /// Something covers it, and its picture is on the way: the page stays in sight until then.
    Waiting,
    /// The picture stands in for the page.
    Held(Arc<Image>),
    /// No picture could be had, so the page is cut away as the interface covers it.
    Failed,
}

/// What painting the page area leaves for the view, which cannot ask for it while it paints.
#[derive(Default)]
pub(super) struct Paint {
    /// How much the page is shrunk to fit its frame.
    pub shrunk: Cell<f64>,
    /// The size of the page area in pixels, which the frame is laid out in.
    pub space: Cell<(f32, f32)>,
    /// Whether the page's next size is waiting for a view of its own.
    pub waiting: Cell<bool>,
    /// The picture that stands for the page while a dialog covers it.
    pub shadow: RefCell<Shadow>,
    /// The numbers of the ruler, which are shaped once.
    pub numbers: Rc<RefCell<Numbers>>,
    /// Where the bands of the ruler go, which only a change of zoom or width moves.
    pub bands: RefCell<Bands>,
}

impl Paint {
    /// A paint of a page that is not shrunk.
    pub(super) fn new() -> Rc<Self> {
        Rc::new(Self {
            shrunk: Cell::new(1.0),
            ..Self::default()
        })
    }
}

/// Where the page goes and what is drawn about it, as one frame knows it.
struct Host {
    webview: Rc<WebView>,
    /// Whether there is a page to show.
    visible: bool,
    frame: Option<Frame>,
    paint: Rc<Paint>,
    view: EntityId,
    border: Hsla,
    /// Where the page is drawn, on systems where it is not a window.
    #[cfg(target_os = "linux")]
    surface: Rc<super::surface::Surface>,
}

/// A whole number of device pixels, which is what a window can be placed at.
#[allow(clippy::cast_possible_truncation)]
fn device_pixels(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

/// Whether `outer` holds all of `inner`.
fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.end().0 >= inner.end().0
        && outer.end().1 >= inner.end().1
}

/// The sizes are a few thousand at most, so they fit an `f32`.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

/// The space kept clear around a responsive frame at the zoom now, as the grips in it grow with
/// the zoom, and so stay as much of it at any zoom.
pub(super) fn margin() -> f32 {
    vireo_ui::zoom::scale(MARGIN)
}

/// The frame in `space`, as it is placed, in pixels.
pub(super) fn placement(frame: &Frame, space: (f32, f32)) -> Placement {
    device::place(
        Size {
            width: f64::from(space.0),
            height: f64::from(space.1),
        },
        frame.size(),
        f64::from(margin()),
        frame.fit,
    )
}

impl Host {
    /// Puts the page window over `bounds`, in the frame if there is one.
    fn place(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        let (origin_x, origin_y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
        let space = (f32::from(bounds.size.width), f32::from(bounds.size.height));
        let (x, y, page_width, page_height, zoom) = match &self.frame {
            Some(frame) => {
                let placed = placement(frame, space);
                (
                    origin_x + narrow(placed.x),
                    origin_y + narrow(placed.y),
                    narrow(placed.size.width),
                    narrow(placed.size.height),
                    placed.zoom,
                )
            }
            None => (origin_x, origin_y, space.0, space.1, 1.0),
        };
        let page = Rect {
            x: device_pixels(x, scale),
            y: device_pixels(y, scale),
            width: device_pixels(page_width, scale),
            height: device_pixels(page_height, scale),
        };
        let mut holes: Vec<Hole> = occlusion::take(window, cx)
            .into_iter()
            .map(|covered| Hole {
                rect: Rect {
                    x: device_pixels(f32::from(covered.bounds.origin.x), scale),
                    y: device_pixels(f32::from(covered.bounds.origin.y), scale),
                    width: device_pixels(f32::from(covered.bounds.size.width), scale),
                    height: device_pixels(f32::from(covered.bounds.size.height), scale),
                },
            })
            .collect();
        let held = self.shade(&mut holes, page, cx);
        let wait = self.webview.set_layout(&Layout {
            bounds: page,
            visible: self.visible && !held,
            zoom,
            viewport: self.frame.as_ref().map(Frame::size),
            dpi: f64::from(scale),
            holes,
        });
        if let Some(wait) = wait
            && !self.paint.waiting.replace(true)
        {
            // The page is resized a few dozen times a second, so this paints again when it
            // can be.
            let (paint, view) = (self.paint.clone(), self.view);
            cx.spawn(async move |cx| {
                cx.background_executor().timer(wait).await;
                paint.waiting.set(false);
                cx.update(|cx| {
                    cx.notify(view);
                    cx.refresh_windows();
                });
            })
            .detach();
        }
        #[cfg(target_os = "linux")]
        self.surface.paint(
            Bounds::new(
                vireo_ui::gpui::point(px(x), px(y)),
                vireo_ui::gpui::size(px(page_width), px(page_height)),
            ),
            zoom,
            self.visible && !held,
            window,
        );
        if self.frame.is_some() && self.visible {
            let frame = Bounds::new(
                vireo_ui::gpui::point(px(x - 1.0), px(y - 1.0)),
                vireo_ui::gpui::size(px(page_width + 2.0), px(page_height + 2.0)),
            );
            window.paint_quad(outline(frame, self.border, BorderStyle::Solid));
        }
        let shrunk = (self.paint.shrunk.replace(zoom) - zoom).abs() > 1e-3;
        let resized = self.paint.space.replace(space) != space;
        if shrunk || resized {
            // Painting does not ask for another frame, so this has to.
            let view = self.view;
            window.on_next_frame(move |_, cx| cx.notify(view));
        }
    }

    /// Settles what stands for the page while the interface covers all of it, and takes the
    /// holes that would hide it out of `holes` when a picture of it can stand in. Whether
    /// the picture is what shows now.
    fn shade(&self, holes: &mut Vec<Hole>, page: Rect, cx: &mut App) -> bool {
        let covered = holes.iter().any(|hole| holds(hole.rect, page));
        let mut shadow = self.paint.shadow.borrow_mut();
        match (&*shadow, covered) {
            (Shadow::Clear, true) if self.visible => {
                self.webview.capture();
                *shadow = Shadow::Waiting;
            }
            (Shadow::Clear, _) => {}
            (_, false) => {
                *shadow = Shadow::Clear;
                cx.notify(self.view);
            }
            _ => {}
        }
        if covered && !matches!(*shadow, Shadow::Failed | Shadow::Clear) {
            holes.retain(|hole| !holds(hole.rect, page));
        }
        matches!(*shadow, Shadow::Held(_))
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
            frame: self.frame.clone(),
            paint: self.paint.clone(),
            view: cx.entity_id(),
            border: theme.border,
            #[cfg(target_os = "linux")]
            surface: self.surface.clone(),
        };
        let desk = if self.frame.is_some() {
            vireo_ui::color(cx.vireo_theme().colors.sidebar_background).into()
        } else {
            background(cx)
        };
        let held = match &*self.paint.shadow.borrow() {
            Shadow::Held(image) => Some(image.clone()),
            _ => None,
        };
        div()
            .id("browser-page")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(desk)
            .when(!showing, |el| el.child(self.render_standin(cx)))
            .when_some(held, |el, image| el.child(self.render_picture(image)))
            .when(showing && self.frame.is_some(), |el| {
                el.child(self.render_grips(cx))
            })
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

    /// The picture of the page, in the place of the page.
    fn render_picture(&self, image: Arc<Image>) -> AnyElement {
        let spot = div().absolute();
        let spot = match &self.frame {
            Some(frame) => {
                let placed = placement(frame, self.paint.space.get());
                spot.left(px(narrow(placed.x)))
                    .top(px(narrow(placed.y)))
                    .w(px(narrow(placed.size.width)))
                    .h(px(narrow(placed.size.height)))
            }
            None => spot.size_full().top_0().left_0(),
        };
        spot.child(img(image).object_fit(ObjectFit::Fill).size_full())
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
                &format!("The browser tab needs {}", RUNTIME.needs),
            )
            .children(RUNTIME.get.map(|(label, page)| {
                Button::new("browser-install", label)
                    .kind(ButtonKind::Secondary)
                    .size(FieldSize::Small)
                    .icon(Lucide::ExternalLink)
                    .on_click(move |_, _, cx| cx.open_url(page))
            }))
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
            Status::Starting | Status::Ready => return self.render_home(cx),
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
