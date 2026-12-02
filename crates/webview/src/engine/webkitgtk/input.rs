//! What the user does to the page, as GTK hears of it.
//!
//! The page is drawn in a window that no screen shows, so no pointer or keyboard is ever over it:
//! the interface sees them, and tells the page what they did. Each is made here into the event that
//! GTK would have received, and handed to GTK as if it had, so that everything the web view does
//! with its input (selecting, dragging, composing, the keys that do something) is its own and not
//! imitated.

use std::ffi::{c_int, c_uint};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;

use super::api::{
    AnyEvent, Api, ButtonEvent, CrossingEvent, FocusEvent, KeyEvent, KeymapKey, MotionEvent, Ptr,
    ScrollEvent, kind,
};
use crate::engine::keys::{character_keyval, keyval_of};
use crate::engine::{Button, Modifiers, Pointer};

const SHIFT: c_uint = 1;
const CONTROL: c_uint = 1 << 2;
const ALT: c_uint = 1 << 3;
/// The state a held button adds is `1 << (7 + number)` for the first five.
const FIRST_BUTTON: c_uint = 1 << 8;

/// How many pixels one unit of a smooth scroll stands for: what `WebKit` scrolls for each.
const SCROLL_STEP: f64 = 40.0;

/// The `time` of an event is a number of milliseconds that only has to grow.
fn now() -> u32 {
    static START: OnceLock<Instant> = OnceLock::new();
    // Wraps after weeks, as the times of GDK do.
    #[allow(clippy::cast_possible_truncation)]
    {
        START.get_or_init(Instant::now).elapsed().as_millis() as u32
    }
}

/// The modifiers as GDK has them in an event's state.
fn state_of(modifiers: Modifiers) -> c_uint {
    let mut state = 0;
    if modifiers.shift {
        state |= SHIFT;
    }
    if modifiers.ctrl {
        state |= CONTROL;
    }
    if modifiers.alt {
        state |= ALT;
    }
    state
}

/// The number GDK gives a button.
fn number_of(button: Button) -> c_uint {
    match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
        Button::Back => 8,
        Button::Forward => 9,
    }
}

/// The part of an event's state that says a button is held; the buttons beyond the fifth have
/// none.
fn mask_of(number: c_uint) -> c_uint {
    if number <= 5 {
        FIRST_BUTTON << (number - 1)
    } else {
        0
    }
}

/// The pointer and the keyboard of the session, which events say they come from. A session
/// without them has none to give, and the events go without.
fn devices(api: &Api) -> (Ptr, Ptr) {
    // SAFETY: on the GTK thread, after GTK opened its display.
    unsafe {
        let seat = (api.display_seat)((api.display_default)());
        if seat.is_null() {
            return (std::ptr::null_mut(), std::ptr::null_mut());
        }
        ((api.seat_pointer)(seat), (api.seat_keyboard)(seat))
    }
}

/// Makes an event of `kind`, lets `fill` set it up, and hands it to GTK: to the widget `target`
/// when there is one, and to the main loop's own routing, which finds the widget by the event's
/// window, when there is not.
///
/// # Safety
/// `Event` is the struct of the event that `kind` is, as `gdk_event_new` makes it.
unsafe fn send<Event>(
    api: &Api,
    kind: c_int,
    device: Ptr,
    target: Ptr,
    fill: impl FnOnce(&mut Event),
) {
    // SAFETY: as the caller promises; the event is made, used and freed here, and GTK copies what
    // it keeps.
    unsafe {
        let event = (api.event_new)(kind);
        fill(&mut *event.cast::<Event>());
        // The event lets go of its window when it is freed, so it is given one more hold of it.
        (api.object_ref)((*event.cast::<AnyEvent>()).window);
        if !device.is_null() {
            (api.event_set_device)(event, device);
            (api.event_set_source_device)(event, device);
        }
        if target.is_null() {
            (api.main_do_event)(event);
        } else {
            (api.widget_event)(target, event);
        }
        (api.event_free)(event);
    }
}

/// Lets the page hear what the pointer does. `held` is the buttons that are down, which the page's
/// drags and selections depend on and which this keeps up to date.
pub(super) fn pointer(
    api: &Api,
    window: Ptr,
    held: &AtomicU32,
    input: Pointer,
    modifiers: Modifiers,
) {
    let (device, _) = devices(api);
    let none = std::ptr::null_mut();
    let state = state_of(modifiers);
    let down = held.load(Ordering::Relaxed);
    // SAFETY: on the GTK thread, with the window of a live view; each struct is the event of the
    // kind it is made as.
    unsafe {
        match input {
            Pointer::Move { x, y } => {
                send::<MotionEvent>(api, kind::MOTION, device, none, |event| {
                    (event.window, event.send_event, event.time) = (window, 1, now());
                    (event.x, event.y, event.x_root, event.y_root) = (x, y, x, y);
                    (event.state, event.device) = (state | down, device);
                });
            }
            Pointer::Press { x, y, button } => {
                let number = number_of(button);
                send::<ButtonEvent>(api, kind::BUTTON_PRESS, device, none, |event| {
                    (event.window, event.send_event, event.time) = (window, 1, now());
                    (event.x, event.y, event.x_root, event.y_root) = (x, y, x, y);
                    (event.state, event.button, event.device) = (state | down, number, device);
                });
                held.fetch_or(mask_of(number), Ordering::Relaxed);
            }
            Pointer::Release { x, y, button } => {
                let number = number_of(button);
                send::<ButtonEvent>(api, kind::BUTTON_RELEASE, device, none, |event| {
                    (event.window, event.send_event, event.time) = (window, 1, now());
                    (event.x, event.y, event.x_root, event.y_root) = (x, y, x, y);
                    (event.state, event.button, event.device) = (state | down, number, device);
                });
                held.fetch_and(!mask_of(number), Ordering::Relaxed);
            }
            Pointer::Leave => {
                send::<CrossingEvent>(api, kind::LEAVE, device, none, |event| {
                    (event.window, event.send_event, event.time) = (window, 1, now());
                    // A normal crossing to a place that is not in the page.
                    (event.mode, event.detail, event.state) = (0, 3, state | down);
                });
            }
            Pointer::Scroll { x, y, dx, dy } => {
                send::<ScrollEvent>(api, kind::SCROLL, device, none, |event| {
                    (event.window, event.send_event, event.time) = (window, 1, now());
                    (event.x, event.y, event.x_root, event.y_root) = (x, y, x, y);
                    // A smooth scroll, which is what a touchpad makes and a wheel is taken for.
                    (event.state, event.direction, event.device) = (state | down, 4, device);
                    (event.delta_x, event.delta_y) = (dx / SCROLL_STEP, dy / SCROLL_STEP);
                });
            }
        }
    }
}

/// Where the keyboard has `symbol`: the number of the key that makes it, and its group. A symbol
/// that no key makes has none, which a page reads as a key that is not on this keyboard.
fn keycode_of(api: &Api, symbol: c_uint) -> (u16, u8) {
    let mut keys: *mut KeymapKey = std::ptr::null_mut();
    let mut count: c_int = 0;
    // SAFETY: on the GTK thread; the keymap is the display's own, and the array it hands over is
    // freed after its first entry is read.
    unsafe {
        let keymap = (api.keymap_for_display)((api.display_default)());
        if (api.keymap_entries)(keymap, symbol, &raw mut keys, &raw mut count) == 0 || count < 1 {
            return (0, 0);
        }
        let first = &*keys;
        let found = (
            u16::try_from(first.keycode).unwrap_or(0),
            u8::try_from(first.group).unwrap_or(0),
        );
        (api.free)(keys.cast());
        found
    }
}

/// Lets the page hear a key go down or come up.
pub(super) fn key(api: &Api, window: Ptr, symbol: c_uint, pressed: bool, modifiers: Modifiers) {
    let (_, device) = devices(api);
    let (code, group) = keycode_of(api, symbol);
    let text = char::from_u32(symbol)
        .filter(|c| !c.is_control())
        .or_else(|| {
            symbol
                .checked_sub(0x0100_0000)
                .and_then(char::from_u32)
                .filter(|_| symbol > 0x0100_00ff)
        })
        .map(String::from)
        .unwrap_or_default();
    let kind = if pressed {
        kind::KEY_PRESS
    } else {
        kind::KEY_RELEASE
    };
    // SAFETY: on the GTK thread with the window of a live view. The text is copied to memory that
    // the event frees with `g_free`, which is `g_malloc`'s.
    unsafe {
        let string = (api.malloc)(text.len() + 1).cast::<u8>();
        std::ptr::copy_nonoverlapping(text.as_ptr(), string, text.len());
        string.add(text.len()).write(0);
        send::<KeyEvent>(api, kind, device, std::ptr::null_mut(), |event| {
            (event.window, event.send_event, event.time) = (window, 1, now());
            (event.state, event.keyval) = (state_of(modifiers), symbol);
            (event.length, event.string) =
                (c_int::try_from(text.len()).unwrap_or(0), string.cast());
            (event.hardware_keycode, event.group) = (code, group);
        });
    }
}

/// Types `text` into the page, as a keyboard that has every character would.
pub(super) fn text(api: &Api, window: Ptr, text: &str) {
    for character in text.chars() {
        let symbol = match character {
            '\n' | '\r' => keyval_of("enter", None, false),
            '\t' => keyval_of("tab", None, false),
            other => character_keyval(other),
        };
        if let Some(symbol) = symbol {
            key(api, window, symbol, true, Modifiers::default());
            key(api, window, symbol, false, Modifiers::default());
        }
    }
}

/// Tells the page that it has the keyboard, or that it has not.
pub(super) fn focus(api: &Api, view: Ptr, window: Ptr, focused: bool) {
    let (_, device) = devices(api);
    // SAFETY: on the GTK thread with a live view and its window. The event goes to the view
    // itself, as a window that is never shown has no toplevel to be given the focus first.
    unsafe {
        if focused {
            (api.widget_grab_focus)(view);
        }
        send::<FocusEvent>(api, kind::FOCUS, device, view, |event| {
            (event.window, event.send_event) = (window, 1);
            event.focus_in = i16::from(focused);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_are_the_state_gdk_has_for_them() {
        let all = Modifiers {
            shift: true,
            ctrl: true,
            alt: true,
        };
        assert_eq!(state_of(all), SHIFT | CONTROL | ALT);
        assert_eq!(state_of(Modifiers::default()), 0);
    }

    #[test]
    fn buttons_have_the_numbers_of_gdk() {
        assert_eq!(number_of(Button::Left), 1);
        assert_eq!(number_of(Button::Middle), 2);
        assert_eq!(number_of(Button::Right), 3);
        assert_eq!(number_of(Button::Back), 8);
        assert_eq!(number_of(Button::Forward), 9);
    }

    #[test]
    fn only_the_first_five_buttons_leave_a_mark_in_the_state() {
        assert_eq!(mask_of(1), 1 << 8);
        assert_eq!(mask_of(3), 1 << 10);
        assert_eq!(mask_of(5), 1 << 12);
        assert_eq!(mask_of(8), 0);
    }
}
