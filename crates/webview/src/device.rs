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

    /// The frame with touch on or off: whether the page is told it runs on a touch device.
    #[must_use]
    pub fn with_touch(self, touch: bool) -> Self {
        Self {
            screen: Screen {
                touch,
                ..self.screen
            },
            ..self
        }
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

/// The finest ticks of the ruler stand at least this far apart on screen, in pixels.
const FINEST_TICK: f64 = 4.0;

/// The numbers of the ruler stand at least this far apart on screen, in pixels.
const LABEL_ROOM: f64 = 44.0;

/// The distances between ticks the ruler picks from, in CSS pixels of width.
const FINE_STEPS: [u32; 4] = [10, 20, 50, 100];

/// The distances between numbers the ruler picks from, in CSS pixels of width.
const LABEL_STEPS: [u32; 6] = [100, 200, 500, 1000, 2000, 5000];

/// How much of the ruler there is on screen for a CSS pixel of width. The frame is centered, so
/// its edge moves half as far as its width grows: the ruler is a scale of widths laid out from
/// the frame's axis, and a mark stands where the frame's edge would be at that width.
fn per_width(zoom: f64) -> f64 {
    zoom.max(MIN_ZOOM) / 2.0
}

/// How coarse the ruler is at a zoom: the distances, in CSS pixels of width, between its ticks
/// and between its numbers. A shrunk page packs more width into a pixel, so its ruler drops the
/// finest ticks and the numbers in between rather than crowd them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scale {
    /// Between two ticks.
    pub fine: u32,
    /// Between two numbers, which is a whole number of ticks.
    pub label: u32,
}

impl Scale {
    /// The scale a ruler has at `zoom`.
    pub fn at(zoom: f64) -> Self {
        let per = per_width(zoom);
        let fine = FINE_STEPS
            .iter()
            .copied()
            .find(|&step| f64::from(step) * per >= FINEST_TICK)
            .unwrap_or(FINE_STEPS[FINE_STEPS.len() - 1]);
        let label = LABEL_STEPS
            .iter()
            .copied()
            .find(|&step| step.is_multiple_of(fine) && f64::from(step) * per >= LABEL_ROOM)
            .unwrap_or(LABEL_STEPS[LABEL_STEPS.len() - 1]);
        Self { fine, label }
    }

    /// How a tick at `width` is drawn.
    fn weight_of(self, width: u32) -> Weight {
        if width.is_multiple_of(self.label) {
            Weight::Label
        } else if self.label.is_multiple_of(2) && width.is_multiple_of(self.label / 2) {
            Weight::Half
        } else {
            Weight::Fine
        }
    }
}

/// How tall a tick of the ruler is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    /// Between the others.
    Fine,
    /// Halfway between two numbers.
    Half,
    /// At a number, which is written beside it.
    Label,
}

/// A tick of the ruler.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    /// The width of a frame whose edge stands here, in CSS pixels.
    pub width: u32,
    /// How far from the frame's axis it is, in pixels on screen.
    pub offset: f64,
    /// How tall it is drawn.
    pub weight: Weight,
}

/// The ticks of the ruler from the axis out to `reach` pixels on screen, at `zoom`. They do not
/// move while the frame is resized, only when the zoom changes, so the frame's edges move along
/// a ruler that stays where it is.
pub fn marks(reach: f64, zoom: f64) -> impl Iterator<Item = Mark> {
    let scale = Scale::at(zoom);
    let per = per_width(zoom);
    // The reach is a few thousand pixels at most, so the count fits.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let count = (reach.max(0.0) / (per * f64::from(scale.fine))).floor() as u32;
    (0..=count).map(move |step| {
        let width = step * scale.fine;
        Mark {
            width,
            offset: f64::from(width) * per,
            weight: scale.weight_of(width),
        }
    })
}

/// Where the ruler's mark for `width` stands, in pixels on screen from the frame's axis.
pub fn offset_of(width: u32, zoom: f64) -> f64 {
    f64::from(width) * per_width(zoom)
}

/// How wide a digit is, in ems, which the room a label needs is judged by.
const GLYPH: f64 = 0.58;

/// A range of widths between two breakpoints, the way a media query names it. The bar of
/// bands over the ruler shows them, and a click on one sets the frame's width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Band {
    /// The breakpoint below the band, or 0.
    pub from: u32,
    /// The breakpoint above it; `None` for the band that goes on forever.
    pub to: Option<u32>,
}

/// The bands the breakpoints cut the widths into, narrowest first.
pub fn bands() -> impl Iterator<Item = Band> {
    std::iter::once(0)
        .chain(BREAKPOINTS.iter().copied())
        .zip(BREAKPOINTS.iter().copied().map(Some).chain([None]))
        .map(|(from, to)| Band { from, to })
}

impl Band {
    /// Whether a frame of `width` is in the band: above its lower breakpoint, and up to and
    /// including its upper one, as a `max-width` query would have it.
    pub fn holds(self, width: u32) -> bool {
        width > self.from && self.to.is_none_or(|to| width <= to)
    }

    /// The width a click on the band gives the frame: the widest the band holds, or where the
    /// open band begins.
    pub fn snap(self) -> u32 {
        self.to.unwrap_or(self.from)
    }

    /// Where the band's edges are, in pixels on screen from the frame's axis at `zoom`; the
    /// open band goes on to `reach`, and none goes past it.
    pub fn edges(self, zoom: f64, reach: f64) -> (f64, f64) {
        let near = offset_of(self.from, zoom);
        let far = self.to.map_or(reach, |to| offset_of(to, zoom));
        (near.min(reach), far.min(reach))
    }

    /// What fits in `room` pixels of a band, written in type `size` pixels tall: the range, then
    /// its upper end, or nothing when even that is too wide.
    pub fn label(self, room: f64, size: f64) -> Option<String> {
        let candidates = match self.to {
            Some(to) => [format!("{}\u{2013}{to}", self.from), to.to_string()],
            None => [format!("{}+", self.from), format!("{}+", self.from)],
        };
        candidates.into_iter().find(|text| {
            // The digits, the dash and the plus are all close to a digit wide.
            let chars = f64::from(u32::try_from(text.chars().count()).unwrap_or(u32::MAX));
            chars * GLYPH * size <= room
        })
    }

    /// What the band is called in a tip.
    pub fn name(self) -> String {
        match self.to {
            Some(to) if self.from == 0 => format!("Up to {to} px"),
            Some(to) => format!("{} \u{2013} {to} px", self.from),
            None => format!("Over {} px", self.from),
        }
    }
}

/// The size at which a frame shown at `zoom` fills `space`, with `margin` kept clear: what a
/// double click on a grip sets. A frame that already fills the space in one direction is
/// already that size in it.
pub fn fill(space: Size, margin: f64, zoom: f64) -> (u32, u32) {
    let zoom = zoom.max(MIN_ZOOM);
    (
        side(((space.width - 2.0 * margin) / zoom).floor()),
        side(((space.height - 2.0 * margin) / zoom).floor()),
    )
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
    fn a_ruler_drops_its_finest_ticks_as_the_page_shrinks() {
        let scale = |fine, label| Scale { fine, label };
        assert_eq!(Scale::at(1.0), scale(10, 100));
        // At 69 % a tick every 10 would be 3.5 pixels from the next.
        assert_eq!(Scale::at(0.69), scale(20, 200));
        assert_eq!(Scale::at(0.25), scale(50, 500));
        for zoom in [0.25, 0.4, 0.69, 0.9, 1.0] {
            let scale = Scale::at(zoom);
            assert!(scale.label.is_multiple_of(scale.fine), "at {zoom}");
        }
    }

    #[test]
    fn the_marks_run_from_the_axis_and_scale_with_the_zoom() {
        let marks: Vec<_> = marks(60.0, 1.0).collect();
        assert_eq!(marks[0].width, 0);
        assert_eq!(marks[0].weight, Weight::Label);
        // A pixel of width is half a pixel on screen, and the last mark is within reach.
        assert!((marks[1].offset - 5.0).abs() < 1e-9);
        assert_eq!(marks.last().map(|mark| mark.width), Some(120));
        let shrunk: Vec<_> = super::marks(60.0, 0.5).collect();
        assert_eq!(shrunk[1].width, 20);
        assert!((shrunk[1].offset - 5.0).abs() < 1e-9);
    }

    #[test]
    fn numbers_and_half_numbers_stand_out_from_the_ticks() {
        let weights: Vec<_> = marks(60.0, 1.0)
            .filter(|mark| mark.width.is_multiple_of(50))
            .map(|mark| (mark.width, mark.weight))
            .collect();
        assert_eq!(
            weights,
            [(0, Weight::Label), (50, Weight::Half), (100, Weight::Label)]
        );
    }

    #[test]
    fn a_mark_stands_where_the_edge_of_a_frame_of_that_width_would() {
        assert!((offset_of(768, 1.0) - 384.0).abs() < 1e-9);
        assert!((offset_of(768, 0.5) - 192.0).abs() < 1e-9);
        // The same place the frame is put in: centered, so its edge is half its width out.
        let placed = place(space(1000.0, 900.0), (768, 800), 16.0, true);
        assert!((placed.x + placed.size.width - (500.0 + offset_of(768, 1.0))).abs() < 1e-9);
    }

    #[test]
    fn the_bands_tile_the_widths_between_the_breakpoints() {
        let all: Vec<_> = bands().collect();
        assert_eq!(all.len(), BREAKPOINTS.len() + 1);
        assert_eq!(
            all[0],
            Band {
                from: 0,
                to: Some(320)
            }
        );
        assert_eq!(
            all[all.len() - 1],
            Band {
                from: 1440,
                to: None
            }
        );
        for pair in all.windows(2) {
            assert_eq!(pair[0].to, Some(pair[1].from));
        }
    }

    #[test]
    fn a_width_is_in_the_band_that_a_max_width_query_would_put_it_in() {
        let holding = |width| bands().find(|band| band.holds(width)).expect("a band");
        assert_eq!(holding(320).to, Some(320));
        assert_eq!(holding(321).from, 320);
        assert_eq!(holding(393).from, 375);
        assert_eq!(holding(4000).to, None);
        // Clicking a band leaves the frame in it.
        for band in bands().filter(|band| band.to.is_some()) {
            assert!(band.holds(band.snap()));
        }
    }

    #[test]
    fn a_band_shows_what_fits_in_its_room() {
        let band = Band {
            from: 375,
            to: Some(768),
        };
        assert_eq!(band.label(80.0, 10.0).as_deref(), Some("375\u{2013}768"));
        assert_eq!(band.label(20.0, 10.0).as_deref(), Some("768"));
        assert_eq!(band.label(8.0, 10.0), None);
        let open = Band {
            from: 1440,
            to: None,
        };
        assert_eq!(open.label(40.0, 10.0).as_deref(), Some("1440+"));
        assert_eq!(band.name(), "375 \u{2013} 768 px");
        assert_eq!(bands().next().expect("first").name(), "Up to 320 px");
        assert_eq!(open.name(), "Over 1440 px");
    }

    #[test]
    fn a_band_ends_where_a_frame_of_its_width_would() {
        let band = Band {
            from: 320,
            to: Some(375),
        };
        assert_eq!(band.edges(1.0, 500.0), (160.0, 187.5));
        // The open band, and any band past the reach, stop at it.
        let open = Band {
            from: 1440,
            to: None,
        };
        assert_eq!(open.edges(1.0, 500.0), (500.0, 500.0));
        let far = Band {
            from: 768,
            to: Some(1024),
        };
        assert_eq!(far.edges(1.0, 400.0), (384.0, 400.0));
    }

    #[test]
    fn a_double_click_fills_the_space_at_the_zoom_the_frame_has() {
        assert_eq!(fill(space(1000.0, 800.0), 16.0, 1.0), (968, 768));
        // A page shrunk to half is twice as large in CSS pixels where it fills the same space.
        assert_eq!(fill(space(1000.0, 800.0), 16.0, 0.5), (1936, 1536));
        assert_eq!(
            fill(space(100.0, 100.0), 16.0, 1.0),
            (*SIDE.start(), *SIDE.start())
        );
        // Nothing changes for a frame that fills the space already.
        let placed = place(space(1000.0, 800.0), (1936, 700), 16.0, true);
        assert_eq!(fill(space(1000.0, 800.0), 16.0, placed.zoom).0, 1936);
    }

    #[test]
    fn touch_can_be_switched_without_changing_the_device() {
        let frame = phone().with_touch(false);
        assert!(!frame.screen.touch);
        assert_eq!(frame.screen.name.as_deref(), Some("iPhone 15"));
        assert!(frame.with_touch(true).screen.touch);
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
