//! Responsive mode: the devices a page can be tried on, and how a frame of
//! their size fits the space the browser has.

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

/// How a page is framed in responsive mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// The size of the screen held upright, and the density that goes with it.
    pub screen: Screen,
    /// Whether the device lies on its side.
    pub rotated: bool,
    /// Shrink the frame to fit the space when it is larger; off, it keeps its
    /// size and the page scrolls.
    pub fit: bool,
}

/// An upright screen: a preset's or a custom size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    /// The preset's name; `None` for a custom size.
    pub name: Option<&'static str>,
    /// The width in CSS pixels.
    pub width: u32,
    /// The height in CSS pixels.
    pub height: u32,
    /// Device pixels to a CSS pixel.
    pub scale: f64,
    /// Whether it is a touch device, which the page is told it is.
    pub touch: bool,
}

impl From<Device> for Screen {
    fn from(device: Device) -> Self {
        Self {
            name: Some(device.name),
            width: device.width,
            height: device.height,
            scale: device.scale,
            touch: device.kind != Kind::Laptop,
        }
    }
}

impl Screen {
    /// A custom size, clamped to what a frame can be.
    pub fn custom(width: u32, height: u32) -> Self {
        Self {
            name: None,
            width: width.clamp(*SIDE.start(), *SIDE.end()),
            height: height.clamp(*SIDE.start(), *SIDE.end()),
            scale: 1.0,
            touch: false,
        }
    }
}

impl Frame {
    /// The first preset that fits phones, fitted to the space.
    pub fn new(screen: Screen) -> Self {
        Self {
            screen,
            rotated: false,
            fit: true,
        }
    }

    /// The size of the page area, in CSS pixels, as the device is held.
    pub fn size(&self) -> (u32, u32) {
        let Screen { width, height, .. } = self.screen;
        if self.rotated {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// The frame after turning the device a quarter.
    #[must_use]
    pub fn rotate(self) -> Self {
        Self {
            rotated: !self.rotated,
            ..self
        }
    }

    /// The frame with a custom width and height, held as the device is.
    #[must_use]
    pub fn resized(self, width: u32, height: u32) -> Self {
        let (width, height) = if self.rotated {
            (height, width)
        } else {
            (width, height)
        };
        Self {
            screen: Screen::custom(width, height),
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

/// Lays a page of `page` CSS pixels out in `space`, centered, shrunk to fit
/// when `fit` is set and it does not. `margin` is kept clear on every side.
/// `dpi` is the screen's own density, which the frame's size is not in.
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
        y: if fit || size.height >= room_h {
            margin
        } else {
            ((space.height - size.height) / 2.0).floor().max(margin)
        },
        size,
        zoom,
    }
}

/// The preset with this name.
pub fn preset(name: &str) -> Option<Device> {
    PRESETS.iter().copied().find(|device| device.name == name)
}

/// The label of a frame: its name or size, with its zoom when shrunk.
pub fn label(frame: &Frame, zoom: f64) -> String {
    let (width, height) = frame.size();
    let size = format!("{width} \u{d7} {height}");
    let shrunk = if zoom < 0.995 {
        format!(" \u{b7} {}%", (zoom * 100.0).round())
    } else {
        String::new()
    };
    match frame.screen.name {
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
        assert_eq!(frame.rotate().size(), (800, 400));
        assert_eq!(frame.rotate().rotate(), frame);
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
    fn a_frame_that_fits_keeps_its_size_and_is_centered() {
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
    fn a_small_frame_without_fit_is_centered_both_ways() {
        let placed = place(space(1000.0, 1000.0), (400, 400), 10.0, false);
        assert_eq!((placed.x, placed.y), (300.0, 300.0));
    }

    #[test]
    fn a_tiny_space_never_makes_the_frame_vanish() {
        let placed = place(space(10.0, 10.0), (4000, 4000), 16.0, true);
        assert!(placed.zoom >= MIN_ZOOM);
        assert!(placed.size.width >= 1.0 && placed.size.height >= 1.0);
    }

    #[test]
    fn labels_name_the_device_size_and_zoom() {
        let phone = Frame::new(Screen::from(preset("iPhone 15").expect("preset")));
        assert_eq!(label(&phone, 1.0), "iPhone 15 \u{b7} 393 \u{d7} 852");
        assert_eq!(
            label(&phone.rotate(), 0.5),
            "iPhone 15 \u{b7} 852 \u{d7} 393 \u{b7} 50%"
        );
        assert_eq!(
            label(&Frame::new(Screen::custom(500, 300)), 1.0),
            "500 \u{d7} 300"
        );
    }
}
