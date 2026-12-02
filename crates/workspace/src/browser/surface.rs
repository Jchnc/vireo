//! The page as the interface draws it, on Linux.
//!
//! Wayland does not let a window hold another, so the web view there is not a window: it draws the
//! page in memory and hands over its pictures. This draws the latest of them where the page goes,
//! like any other picture of the interface, so a menu, a toast or a dialog over the page lies over
//! it with no cutting out; and it is the pointer and the keyboard of the interface that the page
//! is told of, since nothing else is ever over it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use image::{Frame as TextureFrame, RgbaImage};
use vireo_ui::gpui::{
    App, Bounds, Corners, CursorStyle, DispatchPhase, FocusHandle, Hitbox, HitboxBehavior,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers as Held, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, NavigationDirection, Pixels, Point, RenderImage, ScrollEvent,
    Window, px, size,
};
use vireo_webview::{Button, Cursor, Frame, Layout, Modifiers, Pointer, Rect, WebView};

/// How many pixels a line of a wheel that turns by lines stands for.
const LINE: f32 = 40.0;

/// A page that the interface draws.
pub(crate) struct Surface {
    webview: Rc<WebView>,
    /// The focus of the page, which a press in it takes.
    focus: FocusHandle,
    /// The picture of the page that is shown.
    picture: RefCell<Option<Arc<RenderImage>>>,
    /// How the pointer looks over the page.
    cursor: Cell<Cursor>,
    /// How many of the pointer's buttons went down over the page and are not up yet, which keeps
    /// the page hearing the pointer when it leaves, as a selection that is dragged out needs.
    held: Cell<u32>,
    /// Whether the pointer was over the page when it last moved.
    inside: Cell<bool>,
}

/// The pixels of a distance, as the page has them.
fn device(distance: Pixels, scale: f32) -> i32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        (f32::from(distance) * scale).round() as i32
    }
}

fn modifiers_of(held: Held) -> Modifiers {
    Modifiers {
        shift: held.shift,
        ctrl: held.control,
        alt: held.alt,
    }
}

fn button_of(button: MouseButton) -> Button {
    match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
        MouseButton::Navigate(NavigationDirection::Back) => Button::Back,
        MouseButton::Navigate(NavigationDirection::Forward) => Button::Forward,
    }
}

/// How the pointer looks for a cursor the page asks for. The interface has no cursor for a page
/// that is busy or one that has none, so those are the arrow.
fn style_of(cursor: Cursor) -> CursorStyle {
    match cursor {
        Cursor::Default | Cursor::Wait | Cursor::None => CursorStyle::Arrow,
        Cursor::Pointer => CursorStyle::PointingHand,
        Cursor::Text => CursorStyle::IBeam,
        Cursor::Crosshair => CursorStyle::Crosshair,
        Cursor::Grab | Cursor::Move => CursorStyle::OpenHand,
        Cursor::Grabbing => CursorStyle::ClosedHand,
        Cursor::NotAllowed => CursorStyle::OperationNotAllowed,
        Cursor::ColResize => CursorStyle::ResizeColumn,
        Cursor::RowResize => CursorStyle::ResizeRow,
    }
}

/// A picture the renderer can draw, from the pixels of a frame.
fn texture_of(frame: Frame) -> Option<RenderImage> {
    let picture = RgbaImage::from_raw(frame.width, frame.height, frame.bgra)?;
    Some(RenderImage::new(vec![TextureFrame::new(picture)]))
}

impl Surface {
    /// A surface that draws the pictures of `webview`.
    pub(crate) fn new(webview: Rc<WebView>, focus: FocusHandle) -> Rc<Self> {
        Rc::new(Self {
            webview,
            focus,
            picture: RefCell::new(None),
            cursor: Cell::new(Cursor::Default),
            held: Cell::new(0),
            inside: Cell::new(false),
        })
    }

    /// Notes how the page asks the pointer to look.
    pub(crate) fn set_cursor(&self, cursor: Cursor) {
        self.cursor.set(cursor);
    }

    /// Takes the newest picture of the page in the place of the one that is shown, and lets the
    /// renderer go of that.
    fn update(&self, window: &mut Window) {
        let Some(frame) = self.webview.take_frame() else {
            return;
        };
        let start = std::time::Instant::now();
        let Some(texture) = texture_of(frame) else {
            return;
        };
        let old = self.picture.replace(Some(Arc::new(texture)));
        if let Some(old) = old {
            let _ = window.drop_image(old);
        }
        tracing::trace!("web frame: taken in {:?}", start.elapsed());
    }

    /// Lets go of the picture, which the renderer keeps a texture of while it is kept.
    pub(crate) fn release(&self, cx: &mut App) {
        if let Some(old) = self.picture.take() {
            cx.drop_image(old, None);
        }
    }

    /// Makes the page the size of `bounds` and draws its picture there, and lets the page hear what
    /// the pointer does over it. `zoom` is how much the page is shrunk or grown, and `visible`
    /// whether it is shown at all. Called while painting.
    pub(crate) fn paint(
        self: &Rc<Self>,
        bounds: Bounds<Pixels>,
        zoom: f64,
        visible: bool,
        window: &mut Window,
    ) {
        let scale = window.scale_factor();
        self.webview.set_layout(&Layout {
            bounds: Rect {
                x: 0,
                y: 0,
                width: device(bounds.size.width, scale),
                height: device(bounds.size.height, scale),
            },
            visible,
            zoom,
            viewport: None,
            dpi: f64::from(scale),
            holes: Vec::new(),
        });
        self.update(window);
        if !visible {
            return;
        }
        self.draw(bounds, scale, window);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        window.set_cursor_style(style_of(self.cursor.get()), &hitbox);
        self.listen(bounds, scale, &hitbox, window);
    }

    /// Draws the picture at the top left of `bounds`, as it is: a picture that is not the size of
    /// the page yet, since the page was resized a moment ago, is not stretched.
    fn draw(&self, bounds: Bounds<Pixels>, scale: f32, window: &mut Window) {
        let Some(picture) = self.picture.borrow().clone() else {
            return;
        };
        let pixels = picture.size(0);
        #[allow(clippy::cast_precision_loss)]
        let shown = size(
            px(pixels.width.0 as f32 / scale),
            px(pixels.height.0 as f32 / scale),
        );
        let _ = window.paint_image(
            bounds,
            Bounds::new(bounds.origin, shown),
            Corners::default(),
            picture,
            0,
            false,
        );
    }

    /// Hands what the pointer does over `bounds` to the page, in the pixels of the page.
    fn listen(
        self: &Rc<Self>,
        bounds: Bounds<Pixels>,
        scale: f32,
        hitbox: &Hitbox,
        window: &mut Window,
    ) {
        let place = move |position: Point<Pixels>| {
            (
                f64::from(f32::from(position.x - bounds.origin.x) * scale),
                f64::from(f32::from(position.y - bounds.origin.y) * scale),
            )
        };
        let (surface, id) = (Rc::clone(self), hitbox.id);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !id.is_hovered(window) {
                return;
            }
            surface.held.set(surface.held.get() + 1);
            // The page has the keyboard from the click on.
            window.focus(&surface.focus, cx);
            let (x, y) = place(event.position);
            let button = button_of(event.button);
            surface.webview.pointer(
                Pointer::Press { x, y, button },
                modifiers_of(event.modifiers),
            );
        });
        let surface = Rc::clone(self);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
            if phase != DispatchPhase::Bubble || surface.held.get() == 0 {
                return;
            }
            surface.held.set(surface.held.get() - 1);
            let (x, y) = place(event.position);
            let button = button_of(event.button);
            surface.webview.pointer(
                Pointer::Release { x, y, button },
                modifiers_of(event.modifiers),
            );
        });
        let (surface, id) = (Rc::clone(self), hitbox.id);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let over = id.is_hovered(window);
            if over || surface.held.get() > 0 {
                let (x, y) = place(event.position);
                surface
                    .webview
                    .pointer(Pointer::Move { x, y }, modifiers_of(event.modifiers));
            } else if surface.inside.get() {
                surface
                    .webview
                    .pointer(Pointer::Leave, modifiers_of(event.modifiers));
            }
            surface.inside.set(over);
        });
        let (surface, id) = (Rc::clone(self), hitbox.id);
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, _| {
            if phase != DispatchPhase::Bubble || !id.should_handle_scroll(window) {
                return;
            }
            let (x, y) = place(event.position);
            let delta = event.delta.pixel_delta(px(LINE));
            // GPUI scrolls by the distance the content moves, which is up for a turn down.
            surface.webview.pointer(
                Pointer::Scroll {
                    x,
                    y,
                    dx: -f64::from(f32::from(delta.x) * scale),
                    dy: -f64::from(f32::from(delta.y) * scale),
                },
                modifiers_of(event.modifiers),
            );
        });
    }

    /// Lets the page hear a key go down. Whether it has a use for it: a key that is only a
    /// modifier, or that has no name, is left to the interface.
    pub(crate) fn key_down(&self, event: &KeyDownEvent, cx: &mut App) -> bool {
        let stroke = &event.keystroke;
        if self.edit(stroke, cx) {
            return true;
        }
        self.webview.key(
            &stroke.key,
            stroke.key_char.as_deref(),
            true,
            modifiers_of(stroke.modifiers),
        )
    }

    /// Moves text between the page and the clipboard when the keys say to. The clipboard is the
    /// interface's, as a session may give none to a window that has no focus. Whether the stroke
    /// was one of those.
    fn edit(&self, stroke: &Keystroke, cx: &mut App) -> bool {
        let modifiers = stroke.modifiers;
        if !modifiers.control || modifiers.alt || modifiers.shift || modifiers.platform {
            return false;
        }
        match stroke.key.as_str() {
            "c" => self.webview.copy(false),
            "x" => self.webview.copy(true),
            "v" => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.webview.paste(&text);
                }
            }
            _ => return false,
        }
        true
    }

    /// Lets the page hear a key come up.
    pub(crate) fn key_up(&self, event: &KeyUpEvent) {
        let stroke = &event.keystroke;
        self.webview.key(
            &stroke.key,
            stroke.key_char.as_deref(),
            false,
            modifiers_of(stroke.modifiers),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_are_rounded_to_the_pixels_of_the_screen() {
        assert_eq!(device(px(100.0), 1.0), 100);
        assert_eq!(device(px(100.3), 1.25), 125);
        assert_eq!(device(px(0.0), 2.0), 0);
    }

    #[test]
    fn the_pointer_has_a_cursor_for_what_the_page_asks() {
        assert!(matches!(
            style_of(Cursor::Pointer),
            CursorStyle::PointingHand
        ));
        assert!(matches!(style_of(Cursor::Text), CursorStyle::IBeam));
        // The interface has no cursor for a page that is busy, so it keeps the arrow.
        assert!(matches!(style_of(Cursor::Wait), CursorStyle::Arrow));
    }

    #[test]
    fn modifiers_and_buttons_are_the_pages() {
        let held = Held {
            shift: true,
            alt: true,
            ..Held::default()
        };
        assert_eq!(
            modifiers_of(held),
            Modifiers {
                shift: true,
                ctrl: false,
                alt: true
            }
        );
        assert!(matches!(button_of(MouseButton::Right), Button::Right));
        assert!(matches!(
            button_of(MouseButton::Navigate(NavigationDirection::Back)),
            Button::Back
        ));
    }
}
