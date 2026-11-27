//! Where the completion menu and its panel go in the window.
//!
//! Plain numbers in, plain numbers out, in the sizes the interface is written in; a zoomed window
//! scales the places that come out, and unscales the window and the line that go in: the menu hangs under the line being
//! typed, or over it when the window ends first, and the panel goes beside
//! it where there is room, else on the side of the menu that is away from
//! the line. The menu never covers what is being typed, and neither does the
//! panel.

/// Space kept between the popups and the edge of the window.
const MARGIN: f32 = 8.0;
/// Space between the menu and its panel.
const GAP: f32 = 4.0;
/// Space between the line being typed and the menu.
const LINE_GAP: f32 = 2.0;
/// Width of the panel beside the menu.
pub(super) const PANEL_WIDTH: f32 = 380.0;
/// The tallest the panel grows before it scrolls.
const PANEL_MAX_HEIGHT: f32 = 340.0;
/// The least room worth giving a panel above or below the menu.
const PANEL_MIN_HEIGHT: f32 = 96.0;

/// A rectangle, from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    /// The frame `by` times as large and as far from the origin.
    fn scaled(self, by: f32) -> Self {
        Self {
            x: self.x * by,
            y: self.y * by,
            width: self.width * by,
            height: self.height * by,
        }
    }

    fn right(self) -> f32 {
        self.x + self.width
    }

    fn bottom(self) -> f32 {
        self.y + self.height
    }
}

/// The room the popups have: the window, less what is kept clear at its
/// bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Viewport {
    pub width: f32,
    pub height: f32,
}

/// The line being typed: where its text starts and how tall it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

/// Where the menu goes, and whether it is over the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MenuPlace {
    pub frame: Frame,
    pub above_line: bool,
}

impl MenuPlace {
    /// The place `by` times as large, for a window that is zoomed.
    pub(super) fn scaled(self, by: f32) -> Self {
        Self {
            frame: self.frame.scaled(by),
            ..self
        }
    }
}

/// Under the line when the menu fits there, otherwise over it; the menu
/// starts a little before the word it completes and stays inside the window.
pub(super) fn place_menu(line: Line, size: (f32, f32), window: Viewport) -> MenuPlace {
    let (width, height) = size;
    let below = line.y + line.height + LINE_GAP;
    let room_below = window.height - below - MARGIN;
    let above = line.y - height - LINE_GAP;
    let above_line = height > room_below && above > MARGIN;
    let x = (line.x - MARGIN)
        .min(window.width - MARGIN - width)
        .max(MARGIN);
    MenuPlace {
        frame: Frame {
            x,
            y: if above_line { above } else { below },
            width,
            height,
        },
        above_line,
    }
}

/// Which side of the menu the panel is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// After the menu, the usual place.
    Right,
    /// Before the menu, when the window ends first.
    Left,
    /// Under the menu, when there is no room beside it.
    Below,
    /// Over the menu, when it is over the line and there is no room beside it.
    Above,
}

/// Where the panel goes and how big it may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PanelPlace {
    pub side: Side,
    pub x: f32,
    /// The top of the panel, or its bottom when it `grows_up`.
    pub y: f32,
    pub width: f32,
    pub max_height: f32,
    /// The panel hangs from its bottom edge, so that it grows away from the
    /// line being typed.
    pub grows_up: bool,
}

impl PanelPlace {
    /// The place `by` times as large, for a window that is zoomed.
    pub(super) fn scaled(self, by: f32) -> Self {
        Self {
            x: self.x * by,
            y: self.y * by,
            width: self.width * by,
            max_height: self.max_height * by,
            ..self
        }
    }
}

/// Where the panel of `menu` goes. Beside the menu when the window has room
/// for it, on the right first; otherwise over or under the menu, away from
/// the line, as wide as the menu. Nowhere when the window ends before there
/// is room for it there, as a panel pushed back inside would cover the menu.
pub(super) fn place_panel(menu: MenuPlace, window: Viewport) -> Option<PanelPlace> {
    let frame = menu.frame;
    let tallest = PANEL_MAX_HEIGHT.min(window.height - 2.0 * MARGIN);
    let beside = |side: Side, x: f32| {
        // Over the line the panel is level with the bottom of the menu, and
        // grows up from it; otherwise it hangs from the top of the menu. It
        // is as tall as the room that is left on the way it grows.
        let (y, room) = if menu.above_line {
            (frame.bottom(), frame.bottom() - MARGIN)
        } else {
            (frame.y, window.height - frame.y - MARGIN)
        };
        PanelPlace {
            side,
            x,
            y,
            width: PANEL_WIDTH,
            max_height: tallest.min(room),
            grows_up: menu.above_line,
        }
    };
    if frame.right() + GAP + PANEL_WIDTH <= window.width - MARGIN {
        return Some(beside(Side::Right, frame.right() + GAP));
    }
    if frame.x - GAP - PANEL_WIDTH >= MARGIN {
        return Some(beside(Side::Left, frame.x - GAP - PANEL_WIDTH));
    }
    let (side, y, room) = if menu.above_line {
        (Side::Above, frame.y - GAP, frame.y - GAP - MARGIN)
    } else {
        (
            Side::Below,
            frame.bottom() + GAP,
            window.height - frame.bottom() - GAP - MARGIN,
        )
    };
    (room >= PANEL_MIN_HEIGHT).then(|| PanelPlace {
        side,
        x: frame.x,
        y,
        width: frame.width,
        max_height: tallest.min(room),
        grows_up: menu.above_line,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Viewport = Viewport {
        width: 1200.0,
        height: 800.0,
    };
    const MENU: (f32, f32) = (420.0, 248.0);

    fn line(x: f32, y: f32) -> Line {
        Line { x, y, height: 20.0 }
    }

    #[test]
    fn a_zoomed_window_has_the_places_scaled_and_the_layout_unchanged() {
        // The same window and line in the sizes the interface is written in: at twice the zoom the
        // places come out twice as large, and nowhere else than where they are at zoom one.
        let menu = place_menu(line(300.0, 100.0), MENU, WINDOW);
        let panel = place_panel(menu, WINDOW).expect("room for the panel");
        let (big_menu, big_panel) = (menu.scaled(2.0), panel.scaled(2.0));
        assert_eq!(big_menu.frame.x, menu.frame.x * 2.0);
        assert_eq!(big_menu.frame.height, MENU.1 * 2.0);
        assert_eq!(big_menu.above_line, menu.above_line);
        assert_eq!(big_panel.x, panel.x * 2.0);
        assert_eq!(big_panel.width, PANEL_WIDTH * 2.0);
        assert_eq!(big_panel.side, panel.side);
        assert_eq!(big_panel.grows_up, panel.grows_up);
    }

    #[test]
    fn the_menu_hangs_under_the_line_a_little_before_the_word() {
        let place = place_menu(line(300.0, 100.0), MENU, WINDOW);
        assert!(!place.above_line);
        assert_eq!(
            place.frame,
            Frame {
                x: 292.0,
                y: 122.0,
                width: 420.0,
                height: 248.0
            }
        );
    }

    #[test]
    fn the_menu_goes_over_the_line_when_the_window_ends_first() {
        let place = place_menu(line(300.0, 700.0), MENU, WINDOW);
        assert!(place.above_line);
        assert_eq!(place.frame.y, 700.0 - 248.0 - 2.0);
        // Neither way fits: it stays under the line, as there is no better.
        let squeezed = place_menu(
            line(300.0, 100.0),
            MENU,
            Viewport {
                height: 300.0,
                ..WINDOW
            },
        );
        assert!(!squeezed.above_line);
    }

    #[test]
    fn the_menu_stays_inside_the_window() {
        let place = place_menu(line(1100.0, 100.0), MENU, WINDOW);
        assert_eq!(place.frame.right(), 1192.0);
        let left = place_menu(line(2.0, 100.0), MENU, WINDOW);
        assert_eq!(left.frame.x, 8.0);
    }

    #[test]
    fn the_panel_is_beside_the_menu_when_there_is_room() {
        let menu = place_menu(line(300.0, 100.0), MENU, WINDOW);
        let panel = place_panel(menu, WINDOW).expect("room for the panel");
        assert_eq!(panel.side, Side::Right);
        assert_eq!((panel.x, panel.y), (292.0 + 420.0 + 4.0, 122.0));
        assert_eq!(panel.width, PANEL_WIDTH);
        assert!(!panel.grows_up);
    }

    #[test]
    fn the_panel_flips_to_the_left_when_the_right_ends_first() {
        let menu = place_menu(line(600.0, 100.0), MENU, WINDOW);
        let panel = place_panel(menu, WINDOW).expect("room for the panel");
        assert_eq!(panel.side, Side::Left);
        assert_eq!(panel.x, 592.0 - 4.0 - PANEL_WIDTH);
        assert_eq!(panel.y, menu.frame.y);
    }

    #[test]
    fn the_panel_goes_under_the_menu_when_neither_side_has_room() {
        let narrow = Viewport {
            width: 600.0,
            height: 800.0,
        };
        let menu = place_menu(line(100.0, 100.0), MENU, narrow);
        let panel = place_panel(menu, narrow).expect("room for the panel");
        assert_eq!(panel.side, Side::Below);
        assert_eq!((panel.x, panel.width), (menu.frame.x, 420.0));
        assert_eq!(panel.y, menu.frame.bottom() + 4.0);
        assert!(panel.max_height <= PANEL_MAX_HEIGHT);
        assert!(!panel.grows_up);
    }

    #[test]
    fn over_the_line_the_panel_grows_upward_and_never_covers_it() {
        let menu = place_menu(line(300.0, 700.0), MENU, WINDOW);
        assert!(menu.above_line);
        let beside = place_panel(menu, WINDOW).expect("room for the panel");
        assert_eq!(beside.side, Side::Right);
        assert!(beside.grows_up);
        assert_eq!(beside.y, menu.frame.bottom());

        let narrow = Viewport {
            width: 600.0,
            height: 800.0,
        };
        let menu = place_menu(line(100.0, 700.0), MENU, narrow);
        let above = place_panel(menu, narrow).expect("room for the panel");
        assert_eq!(above.side, Side::Above);
        assert!(above.grows_up);
        assert_eq!(above.y, menu.frame.y - 4.0);
        // It ends where the menu starts, above the line.
        assert!(above.y <= 700.0);
    }

    #[test]
    fn a_short_window_limits_the_panel_to_what_it_has() {
        let short = Viewport {
            width: 1200.0,
            height: 200.0,
        };
        let menu = place_menu(line(300.0, 20.0), (420.0, 100.0), short);
        let panel = place_panel(menu, short).expect("room for the panel");
        assert_eq!(panel.max_height, 200.0 - 42.0 - 8.0);
    }

    #[test]
    fn the_panel_beside_the_menu_ends_inside_the_window() {
        let menu = place_menu(line(300.0, 480.0), MENU, WINDOW);
        let panel = place_panel(menu, WINDOW).expect("room for the panel");
        assert_eq!(panel.side, Side::Right);
        assert!(panel.y + panel.max_height <= WINDOW.height - 8.0);
        let over = place_menu(line(300.0, 700.0), MENU, WINDOW);
        let panel = place_panel(over, WINDOW).expect("room for the panel");
        assert!(panel.y - panel.max_height >= 8.0);
    }

    #[test]
    fn a_window_too_short_over_the_menu_has_no_panel() {
        // A narrow window, and a menu over the line near the top of it: the panel would have to
        // be pushed back inside, over the menu.
        let narrow = Viewport {
            width: 600.0,
            height: 300.0,
        };
        let menu = place_menu(line(100.0, 270.0), MENU, narrow);
        assert!(menu.above_line);
        assert_eq!(place_panel(menu, narrow), None);
        // Under the line the same goes for a window that ends soon after the menu.
        let short = Viewport {
            width: 600.0,
            height: 380.0,
        };
        let menu = place_menu(line(100.0, 20.0), MENU, short);
        assert!(!menu.above_line);
        assert_eq!(place_panel(menu, short), None);
    }
}
