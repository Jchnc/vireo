//! Responsive mode: the devices a page can be tried on, how a frame of
//! their size fits the space the browser has, and how a hand resizes it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// The kind of a device, which groups the presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A phone.
    Phone,
    /// A tablet.
    Tablet,
    /// A laptop or desktop screen.
    Laptop,
}

/// A device a page is tried on, in CSS pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Device {
    /// The name the picker shows.
    pub name: &'static str,
    /// What kind of device it is.
    pub kind: Kind,
    /// The width of the screen held upright.
    pub width: u32,
    /// The height of the screen held upright.
    pub height: u32,
    /// Device pixels to a CSS pixel.
    pub scale: f64,
}

const fn device(name: &'static str, kind: Kind, width: u32, height: u32, scale: f64) -> Device {
    Device {
        name,
        kind,
        width,
        height,
        scale,
    }
}

/// The presets, phones first, then tablets and laptops.
pub const PRESETS: &[Device] = &[
    device("iPhone SE", Kind::Phone, 375, 667, 2.0),
    device("iPhone 15", Kind::Phone, 393, 852, 3.0),
    device("Pixel 8", Kind::Phone, 412, 915, 2.625),
    device("Galaxy Fold, folded", Kind::Phone, 280, 653, 3.0),
    device("iPad Mini", Kind::Tablet, 768, 1024, 2.0),
    device("iPad Pro 11", Kind::Tablet, 834, 1194, 2.0),
    device("Laptop", Kind::Laptop, 1280, 800, 1.0),
    device("Laptop, large", Kind::Laptop, 1440, 900, 1.0),
    device("Desktop", Kind::Laptop, 1920, 1080, 1.0),
];

/// The smallest and largest side a custom size may have, in CSS pixels.
pub const SIDE: std::ops::RangeInclusive<u32> = 120..=4000;

/// The widths where pages commonly change their layout, which the ruler over
/// the frame marks.
pub const BREAKPOINTS: &[u32] = &[320, 375, 768, 1024, 1280, 1440];

/// The densities the picker offers besides the screen's own, in device pixels
/// to a CSS pixel.
pub const DENSITIES: &[f64] = &[1.0, 1.5, 2.0, 2.625, 3.0];

/// The most devices a person can save.
pub const MAX_SAVED: usize = 24;

/// How a screen is shown to the page: a preset, a saved device, or a size
/// that was typed or dragged.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// The device's name; `None` for a size that is no device.
    pub name: Option<Arc<str>>,
    /// The width in CSS pixels, held upright.
    pub width: u32,
    /// The height in CSS pixels, held upright.
    pub height: u32,
    /// Device pixels to a CSS pixel; `None` is the screen's own.
    pub scale: Option<f64>,
    /// Whether it is a touch device, which the page is told it is.
    pub touch: bool,
    /// Whether it is small enough that its pages are told so, by the user agent of a phone.
    /// Resizing a device does not change it, or a page would load again as it passed a width.
    pub mobile: bool,
}

/// The shorter side under which a touch device is a phone, in CSS pixels.
const PHONE_SIDE: u32 = 600;

impl From<Device> for Screen {
    fn from(device: Device) -> Self {
        Self {
            name: Some(Arc::from(device.name)),
            width: device.width,
            height: device.height,
            scale: Some(device.scale),
            touch: device.kind != Kind::Laptop,
            mobile: device.kind == Kind::Phone,
        }
    }
}

impl Screen {
    /// A size that is no device, clamped to what a frame can be.
    pub fn custom(width: u32, height: u32) -> Self {
        Self {
            name: None,
            width: width.clamp(*SIDE.start(), *SIDE.end()),
            height: height.clamp(*SIDE.start(), *SIDE.end()),
            scale: None,
            touch: false,
            mobile: false,
        }
    }
}

/// A device the person saved: a name for a size, with the density and touch it
/// is tried with. It is kept in the user's settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// The name the picker shows.
    pub name: String,
    /// The width of the screen held upright, in CSS pixels.
    pub width: u32,
    /// The height of the screen held upright, in CSS pixels.
    pub height: u32,
    /// Device pixels to a CSS pixel; left out for the screen's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// Whether the page is told it runs on a touch device.
    #[serde(default)]
    pub touch: bool,
}

impl Saved {
    /// The screen this device is.
    pub fn screen(&self) -> Screen {
        Screen {
            name: Some(Arc::from(self.name.as_str())),
            touch: self.touch,
            mobile: self.touch && self.width.min(self.height) < PHONE_SIDE,
            scale: self.scale,
            ..Screen::custom(self.width, self.height)
        }
    }

    /// `frame`'s screen under `name`, held upright.
    pub fn of(name: &str, frame: &Frame) -> Self {
        let (width, height) = frame.screen_size();
        Self {
            name: name.trim().to_owned(),
            width,
            height,
            scale: frame.screen.scale,
            touch: frame.screen.touch,
        }
    }

    /// Whether this is a device a picker could list: it has a name, and sides and a density a
    /// frame can have.
    fn is_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && SIDE.contains(&self.width)
            && SIDE.contains(&self.height)
            && self.scale.is_none_or(|scale| (0.5..=8.0).contains(&scale))
    }
}

/// The devices of a settings file, cleaned: those a picker can list, each name once (the
/// later of two alike wins) and no more than [`MAX_SAVED`].
pub fn tidy(devices: &[Saved]) -> Vec<Saved> {
    let mut tidy: Vec<Saved> = Vec::new();
    for device in devices.iter().filter(|device| device.is_valid()) {
        let device = Saved {
            name: device.name.trim().to_owned(),
            ..device.clone()
        };
        match tidy
            .iter_mut()
            .find(|known| same_name(&known.name, &device.name))
        {
            Some(known) => *known = device,
            None => tidy.push(device),
        }
    }
    tidy.truncate(MAX_SAVED);
    tidy
}

/// Whether two device names are one, as the picker tells names apart.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// `devices` with `device` added, or replacing the one of its name. `None` when the device
/// is not one a picker could list, or the list is full.
pub fn with_saved(devices: &[Saved], device: Saved) -> Option<Vec<Saved>> {
    if !device.is_valid() {
        return None;
    }
    let mut next = devices.to_vec();
    match next
        .iter()
        .position(|known| same_name(&known.name, &device.name))
    {
        Some(at) => next[at] = device,
        None if next.len() < MAX_SAVED => next.push(device),
        None => return None,
    }
    Some(next)
}

/// `devices` without the one called `name`.
pub fn without_saved(devices: &[Saved], name: &str) -> Vec<Saved> {
    devices
        .iter()
        .filter(|device| !same_name(&device.name, name))
        .cloned()
        .collect()
}

/// How a page is framed in responsive mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The size of the screen held upright, and the density that goes with it.
    pub screen: Screen,
    /// Whether the device lies on its side.
    pub rotated: bool,
    /// Shrink the frame to fit the space when it is larger; off, it keeps its
    /// size and what does not fit is cut.
    pub fit: bool,
}

impl Frame {
    /// A frame of `screen`, held upright and fitted to the space.
    pub fn new(screen: Screen) -> Self {
        Self {
            screen,
            rotated: false,
            fit: true,
        }
    }

    /// The size of the page area, in CSS pixels, as the device is held.
    pub fn size(&self) -> (u32, u32) {
        let (width, height) = self.screen_size();
        if self.rotated {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The size of the screen held upright.
    fn screen_size(&self) -> (u32, u32) {
        (self.screen.width, self.screen.height)
    }

    /// The frame after turning the device a quarter.
    #[must_use]
    pub fn rotate(self) -> Self {
        Self {
            rotated: !self.rotated,
            ..self
        }
    }

    /// The frame with a width and height as the device is held, which is no device
    /// any more, though it keeps the density and the touch of the one it was.
    #[must_use]
    pub fn resized(self, width: u32, height: u32) -> Self {
        let (width, height) = if self.rotated {
            (height, width)
        } else {
            (width, height)
        };
        Self {
            screen: Screen {
                name: None,
                ..Screen::custom(width, height)
            }
            .keeping(&self.screen),
            ..self
        }
    }

    /// The frame with another density: `None` for the screen's own.
    #[must_use]
    pub fn with_scale(self, scale: Option<f64>) -> Self {
        Self {
            screen: Screen {
                scale,
                ..self.screen
            },
            ..self
        }
    }

    /// The frame shown at its size, or shrunk to fit.
    #[must_use]
    pub fn with_fit(self, fit: bool) -> Self {
        Self { fit, ..self }
    }
}

impl Screen {
    /// This screen with the density and touch of `other`.
    fn keeping(self, other: &Self) -> Self {
        Self {
            scale: other.scale,
            touch: other.touch,
            mobile: other.mobile,
            ..self
        }
    }
}

/// A size in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    /// Across.
    pub width: f64,
    /// Down.
    pub height: f64,
}

/// Where the frame goes in the space, and how much it is shrunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// The left edge, relative to the space.
    pub x: f64,
    /// The top edge, relative to the space.
    pub y: f64,
    /// The frame's size on screen.
    pub size: Size,
    /// How much the page is shrunk: 1 is full size.
    pub zoom: f64,
}

/// The least a frame is shrunk to, so it never vanishes in a tiny window.
const MIN_ZOOM: f64 = 0.25;

/// Lays a page of `page` CSS pixels out in `space`: centered across, against the top, and
/// shrunk to fit when `fit` is set and it does not. `margin` is kept clear on every side.
pub fn place(space: Size, page: (u32, u32), margin: f64, fit: bool) -> Placement {
    let page = Size {
        width: f64::from(page.0),
        height: f64::from(page.1),
    };
    let room_w = (space.width - 2.0 * margin).max(1.0);
    let room_h = (space.height - 2.0 * margin).max(1.0);
    let zoom = if fit {
        (room_w / page.width)
            .min(room_h / page.height)
            .clamp(MIN_ZOOM, 1.0)
    } else {
        1.0
    };
    let size = Size {
        width: (page.width * zoom).min(room_w).floor(),
        height: (page.height * zoom).min(room_h).floor(),
    };
    Placement {
        x: ((space.width - size.width) / 2.0).floor(),
        y: margin,
        size,
        zoom,
    }
}

/// The preset with this name.
pub fn preset(name: &str) -> Option<Device> {
    PRESETS.iter().copied().find(|device| device.name == name)
}

/// The size of a frame as it is read out: `393 × 852`.
pub fn size_text(size: (u32, u32)) -> String {
    format!("{} \u{d7} {}", size.0, size.1)
}

/// The label of a density: `Auto` or `2×`.
pub fn density_text(scale: Option<f64>) -> String {
    match scale {
        None => "Auto".to_owned(),
        Some(scale) => format!("{scale}\u{d7}"),
    }
}

/// A breakpoint on the ruler over the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tick {
    /// The width it stands for, in CSS pixels.
    pub width: u32,
    /// Where the frame's right edge would be at that width, in pixels from the space's left edge.
    pub x: f64,
}

/// The ruler's ticks for a frame shown at `zoom` in `space_width`: the right edge of a frame
/// is where the frame, which is centered, would end at each breakpoint, so a tick lines up
/// with the right-hand handle of a frame of that width. Breakpoints that would end past
/// `room` from the space's right edge are left out.
pub fn ticks(space_width: f64, zoom: f64, room: f64) -> Vec<Tick> {
    BREAKPOINTS
        .iter()
        .map(|&width| Tick {
            width,
            x: (space_width / 2.0 + f64::from(width) * zoom / 2.0).floor(),
        })
        .filter(|tick| tick.x <= space_width - room)
        .collect()
}

/// The part of a frame a drag takes hold of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    /// The right edge, which sets the width.
    Right,
    /// The bottom edge, which sets the height.
    Bottom,
    /// The corner, which sets both.
    Corner,
}

/// How near, in pixels on screen, a drag comes to a breakpoint before it sticks to it.
const SNAP: f64 = 5.0;

/// A resize by hand, from where the pointer went down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drag {
    /// What was taken hold of.
    pub grip: Grip,
    /// The frame's size when the pointer went down, in CSS pixels.
    pub start: (u32, u32),
    /// Where the pointer went down, in pixels of the window.
    pub from: (f64, f64),
    /// How much the page was shrunk, which a pixel of the pointer is worth more than.
    pub zoom: f64,
}

impl Drag {
    /// The size the frame has once the pointer is at `at`. The frame is centered across, so
    /// its right edge follows the pointer by growing twice as fast as the pointer moves; its
    /// bottom edge, which is not, moves with it. The width sticks to a breakpoint that is
    /// near unless `snap` is off, and both are kept within [`SIDE`].
    pub fn size(&self, at: (f64, f64), snap: bool) -> (u32, u32) {
        let zoom = self.zoom.max(f64::EPSILON);
        let width = match self.grip {
            Grip::Right | Grip::Corner => {
                let wide = f64::from(self.start.0) + 2.0 * (at.0 - self.from.0) / zoom;
                if snap {
                    stick(wide, SNAP * 2.0 / zoom)
                } else {
                    wide
                }
            }
            Grip::Bottom => f64::from(self.start.0),
        };
        let height = match self.grip {
            Grip::Bottom | Grip::Corner => f64::from(self.start.1) + (at.1 - self.from.1) / zoom,
            Grip::Right => f64::from(self.start.1),
        };
        (side(width), side(height))
    }
}

/// `width` as the breakpoint within `reach` of it, if there is one.
fn stick(width: f64, reach: f64) -> f64 {
    BREAKPOINTS
        .iter()
        .map(|&breakpoint| f64::from(breakpoint))
        .find(|breakpoint| (breakpoint - width).abs() <= reach)
        .unwrap_or(width)
}

/// A side rounded to whole pixels and kept within [`SIDE`].
fn side(length: f64) -> u32 {
    // Clamped to a few thousand first, so the cast cannot overflow.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pixels = length
        .round()
        .clamp(f64::from(*SIDE.start()), f64::from(*SIDE.end())) as u32;
    pixels
}

/// The label of a frame: its name or size, with its zoom when shrunk.
pub fn label(frame: &Frame, zoom: f64) -> String {
    let size = size_text(frame.size());
    let shrunk = if zoom < 0.995 {
        format!(" \u{b7} {}%", (zoom * 100.0).round())
    } else {
        String::new()
    };
    match &frame.screen.name {
        Some(name) => format!("{name} \u{b7} {size}{shrunk}"),
        None => format!("{size}{shrunk}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(width: f64, height: f64) -> Size {
        Size { width, height }
    }

    fn phone() -> Frame {
        Frame::new(Screen::from(preset("iPhone 15").expect("preset")))
    }

    #[test]
    fn presets_are_named_once_and_found_by_name() {
        for (index, device) in PRESETS.iter().enumerate() {
            assert_eq!(preset(device.name), Some(*device));
            assert!(
                PRESETS[index + 1..]
                    .iter()
                    .all(|other| other.name != device.name),
                "{} twice",
                device.name
            );
            assert!(SIDE.contains(&device.width) && SIDE.contains(&device.height));
        }
        assert_eq!(preset("Nokia 3310"), None);
    }

    #[test]
    fn phones_and_tablets_are_touch_and_laptops_are_not() {
        assert!(Screen::from(preset("iPhone 15").expect("preset")).touch);
        assert!(Screen::from(preset("iPad Mini").expect("preset")).touch);
        assert!(!Screen::from(preset("Laptop").expect("preset")).touch);
        assert!(!Screen::custom(500, 500).touch);
    }

    #[test]
    fn rotating_swaps_the_sides_and_back() {
        let frame = Frame::new(Screen::custom(400, 800));
        assert_eq!(frame.size(), (400, 800));
        assert_eq!(frame.clone().rotate().size(), (800, 400));
        assert_eq!(frame.clone().rotate().rotate(), frame);
    }

    #[test]
    fn a_custom_size_is_kept_as_the_device_is_held() {
        let landscape = Frame::new(Screen::custom(400, 800))
            .rotate()
            .resized(900, 500);
        assert_eq!(landscape.size(), (900, 500));
        assert_eq!(landscape.screen.width, 500);
        assert_eq!(Screen::custom(1, 99999).width, *SIDE.start());
        assert_eq!(Screen::custom(1, 99999).height, *SIDE.end());
    }

    #[test]
    fn resizing_a_device_keeps_its_density_and_touch_but_not_its_name() {
        let frame = phone().resized(500, 700);
        assert_eq!(frame.screen.name, None);
        assert_eq!(frame.screen.scale, Some(3.0));
        assert!(frame.screen.touch);
        assert_eq!(frame.size(), (500, 700));
    }

    #[test]
    fn only_small_touch_devices_are_phones_to_a_page() {
        assert!(phone().screen.mobile);
        assert!(!Screen::from(preset("iPad Mini").expect("preset")).mobile);
        assert!(!Screen::from(preset("Laptop").expect("preset")).mobile);
        // Dragging a phone wide does not make it a laptop, or its pages would load again.
        assert!(phone().resized(1200, 800).screen.mobile);
        let watch = Saved {
            name: "Watch".into(),
            width: 200,
            height: 240,
            scale: None,
            touch: true,
        };
        assert!(watch.screen().mobile);
        assert!(
            !Saved {
                touch: false,
                ..watch
            }
            .screen()
            .mobile
        );
    }

    #[test]
    fn the_density_is_the_screens_own_until_one_is_picked() {
        let frame = Frame::new(Screen::custom(500, 500));
        assert_eq!(frame.screen.scale, None);
        assert_eq!(density_text(None), "Auto");
        let picked = frame.with_scale(Some(2.625));
        assert_eq!(picked.screen.scale, Some(2.625));
        assert_eq!(density_text(picked.screen.scale), "2.625\u{d7}");
        assert_eq!(density_text(Some(2.0)), "2\u{d7}");
    }

    #[test]
    fn a_frame_that_fits_keeps_its_size_and_is_centered_across() {
        let placed = place(space(1000.0, 900.0), (400, 800), 16.0, true);
        assert!((placed.zoom - 1.0).abs() < f64::EPSILON);
        assert_eq!(placed.size, space(400.0, 800.0));
        assert_eq!(placed.x, 300.0);
        assert_eq!(placed.y, 16.0);
    }

    #[test]
    fn a_larger_frame_shrinks_by_the_tighter_side() {
        let placed = place(space(1000.0, 500.0), (1000, 1000), 0.0, true);
        assert!((placed.zoom - 0.5).abs() < 1e-9);
        assert_eq!(placed.size, space(500.0, 500.0));
        assert_eq!(placed.x, 250.0);
        let wide = place(space(500.0, 1000.0), (1000, 1000), 0.0, true);
        assert!((wide.zoom - 0.5).abs() < 1e-9);
    }

    #[test]
    fn without_fit_the_frame_is_cut_to_the_space() {
        let placed = place(space(600.0, 400.0), (1280, 800), 10.0, false);
        assert!((placed.zoom - 1.0).abs() < f64::EPSILON);
        assert_eq!(placed.size, space(580.0, 380.0));
        assert_eq!((placed.x, placed.y), (10.0, 10.0));
    }

    #[test]
    fn a_small_frame_hangs_from_the_top_so_its_bottom_edge_can_be_dragged() {
        let placed = place(space(1000.0, 1000.0), (400, 400), 10.0, false);
        assert_eq!((placed.x, placed.y), (300.0, 10.0));
    }

    #[test]
    fn a_tiny_space_never_makes_the_frame_vanish() {
        let placed = place(space(10.0, 10.0), (4000, 4000), 16.0, true);
        assert!(placed.zoom >= MIN_ZOOM);
        assert!(placed.size.width >= 1.0 && placed.size.height >= 1.0);
    }

    #[test]
    fn labels_name_the_device_size_and_zoom() {
        assert_eq!(label(&phone(), 1.0), "iPhone 15 \u{b7} 393 \u{d7} 852");
        assert_eq!(
            label(&phone().rotate(), 0.5),
            "iPhone 15 \u{b7} 852 \u{d7} 393 \u{b7} 50%"
        );
        assert_eq!(
            label(&Frame::new(Screen::custom(500, 300)), 1.0),
            "500 \u{d7} 300"
        );
    }

    fn drag(grip: Grip) -> Drag {
        Drag {
            grip,
            start: (500, 600),
            from: (100.0, 100.0),
            zoom: 1.0,
        }
    }

    #[test]
    fn the_right_edge_follows_the_pointer_by_growing_twice_as_fast() {
        assert_eq!(drag(Grip::Right).size((150.0, 300.0), false), (600, 600));
        assert_eq!(drag(Grip::Right).size((50.0, 0.0), false), (400, 600));
    }

    #[test]
    fn the_bottom_edge_moves_with_the_pointer_and_leaves_the_width() {
        assert_eq!(drag(Grip::Bottom).size((900.0, 160.0), false), (500, 660));
    }

    #[test]
    fn the_corner_sets_both_sides() {
        assert_eq!(drag(Grip::Corner).size((120.0, 140.0), false), (540, 640));
    }

    #[test]
    fn a_shrunk_page_grows_faster_than_the_pointer() {
        let mut shrunk = drag(Grip::Corner);
        shrunk.zoom = 0.5;
        assert_eq!(shrunk.size((120.0, 130.0), false), (580, 660));
    }

    #[test]
    fn a_drag_stays_within_the_sides_a_frame_can_have() {
        assert_eq!(
            drag(Grip::Corner).size((-9000.0, -9000.0), false),
            (*SIDE.start(), *SIDE.start())
        );
        assert_eq!(
            drag(Grip::Corner).size((90000.0, 90000.0), false),
            (*SIDE.end(), *SIDE.end())
        );
    }

    #[test]
    fn a_drag_sticks_to_a_breakpoint_that_is_near_unless_asked_not_to() {
        // 768 is 268 wider than the start; the pointer is a pixel short of it.
        let at = (100.0 + 133.0, 100.0);
        assert_eq!(drag(Grip::Right).size(at, true).0, 768);
        assert_eq!(drag(Grip::Right).size(at, false).0, 766);
        // Far from every breakpoint nothing sticks.
        assert_eq!(drag(Grip::Right).size((190.0, 100.0), true).0, 680);
    }

    #[test]
    fn ticks_stand_where_a_frame_of_that_width_would_end() {
        let marks = ticks(1000.0, 1.0, 12.0);
        let seen: Vec<_> = marks.iter().map(|tick| (tick.width, tick.x)).collect();
        // Nothing is marked where it would end past the room kept at the edge.
        assert_eq!(seen, [(320, 660.0), (375, 687.0), (768, 884.0)]);
        // Shrinking the page pulls every tick in.
        let shrunk = ticks(1000.0, 0.5, 12.0);
        assert_eq!(shrunk.len(), BREAKPOINTS.len());
        assert_eq!(shrunk[0].x, 580.0);
    }

    fn saved(name: &str, width: u32) -> Saved {
        Saved {
            name: name.to_owned(),
            width,
            height: 800,
            scale: Some(2.0),
            touch: true,
        }
    }

    #[test]
    fn a_saved_device_is_the_screen_it_was_taken_from() {
        let frame = phone().rotate();
        let taken = Saved::of("  My phone ", &frame);
        // Held upright: what a frame turns is the device's side, not its size.
        assert_eq!(
            (taken.name.as_str(), taken.width, taken.height),
            ("My phone", 393, 852)
        );
        assert_eq!(taken.scale, Some(3.0));
        let screen = taken.screen();
        assert_eq!(screen.name.as_deref(), Some("My phone"));
        assert!(screen.touch);
    }

    #[test]
    fn saving_a_name_again_replaces_the_device() {
        let devices = with_saved(&[], saved("Kiosk", 1080)).expect("room");
        let devices = with_saved(&devices, saved("kiosk ", 1200)).expect("replaces");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].width, 1200);
        let devices = with_saved(&devices, saved("Tablet", 900)).expect("room");
        assert_eq!(devices.len(), 2);
        assert_eq!(without_saved(&devices, "KIOSK").len(), 1);
    }

    #[test]
    fn devices_a_picker_cannot_list_are_not_saved() {
        assert_eq!(with_saved(&[], saved("  ", 500)), None);
        assert_eq!(with_saved(&[], saved("Tiny", 5)), None);
        let mut odd = saved("Dense", 500);
        odd.scale = Some(40.0);
        assert_eq!(with_saved(&[], odd), None);
    }

    #[test]
    fn the_list_has_a_limit() {
        let mut devices = Vec::new();
        for index in 0..MAX_SAVED {
            devices = with_saved(&devices, saved(&format!("D{index}"), 500)).expect("room");
        }
        assert_eq!(with_saved(&devices, saved("One more", 500)), None);
        // But a name that is there already still takes the new size.
        assert!(with_saved(&devices, saved("d3", 700)).is_some());
    }

    #[test]
    fn a_settings_list_is_tidied_when_read() {
        let read = tidy(&[
            saved("A", 500),
            saved("", 500),
            saved("a", 600),
            saved("B", 5),
            saved("C", 700),
        ]);
        let names: Vec<_> = read
            .iter()
            .map(|device| (device.name.as_str(), device.width))
            .collect();
        assert_eq!(names, [("a", 600), ("C", 700)]);
    }

    #[test]
    fn saved_devices_read_and_write_as_the_settings_file_has_them() {
        let read: Vec<Saved> = serde_json::from_str(
            r#"[{"name":"Kiosk","width":1080,"height":1920},{"name":"Watch","width":200,"height":240,"scale":2,"touch":true}]"#,
        )
        .expect("parses");
        assert_eq!(read[0].scale, None);
        assert!(!read[0].touch);
        assert_eq!(read[1].scale, Some(2.0));
        let written = serde_json::to_string(&read[0]).expect("serializes");
        assert_eq!(
            written,
            r#"{"name":"Kiosk","width":1080,"height":1920,"touch":false}"#
        );
    }
}
