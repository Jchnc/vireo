//! The tab of a tab strip.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, Hsla, Image, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, RenderOnce, SharedString, Stateful, Styled, Window, div, hsla,
    img, px,
};

use super::delegate_element;
use crate::FileIcon;
use crate::form::{FieldSize, IconButton};
use crate::loading::Spinner;
use crate::tip::{self, Tip};
use crate::zoom::{crisp, hairline, zoomed};

/// Name of the group the close button appears with.
const GROUP: &str = "vireo-tab-item";

/// Side of the slot the close button and the dirty dot share.
const SLOT: f32 = 16.0;

/// Size of the dirty dot.
const DOT: f32 = 7.0;

/// The same in a pill, which is lower: the slot, the dot and the label.
const PILL_SLOT: f32 = 14.0;
const PILL_DOT: f32 = 6.0;
const PILL_TEXT: f32 = 12.0;

/// Size of the icon before a label.
const ICON: f32 = 13.0;

/// Size of the label of a tab.
const TEXT: f32 = 12.5;

/// Thickness of the line that marks a tab as part of a group.
const UNDERLINE: f32 = 2.0;

/// Maximum width of a chip, past which its label is cut off.
const CHIP_MAX_WIDTH: f32 = 180.0;

/// How much of its hue the icon of a tab that is not showing keeps, so the
/// selected tab is the one that stands out.
const QUIET_ICON: f32 = 0.7;

/// Height of a pill.
pub const PILL_HEIGHT: f32 = 22.0;
/// Corner radius of a pill tab: a rounded rectangle rather than a capsule,
/// which keeps labels square to the strip.
pub const PILL_RADIUS: f32 = 5.0;

/// Maximum width of a pill or compact tab, past which its label is cut off.
const PILL_MAX_WIDTH: f32 = 240.0;
/// The least a pill gives its width up to, at a zoom of one: its padding and the start of its
/// label, which is cut off with an ellipsis.
pub const PILL_MIN_WIDTH: f32 = 44.0;

/// Corner radius of the top of a compact tab.
pub const COMPACT_RADIUS: f32 = 6.0;

/// How long the accent cap on the selected compact tab of the focused group
/// is, and how thick; it is inset by the corner radius so it runs along the
/// straight part of the edge.
const CAP_THICKNESS: f32 = 2.0;

/// How much of the accent that cap is drawn in.
const CAP_STRENGTH: f32 = 0.9;

/// Height of a row of a tab list.
pub const ROW_HEIGHT: f32 = 26.0;

/// The accent mark at the left of the selected row: how long and wide it
/// is, and how far from the edge.
const MARK_LENGTH: f32 = 14.0;
const MARK_WIDTH: f32 = 3.0;
const MARK_INSET: f32 = 5.0;

/// How much accent the selected row of a focused list is tinted with, and
/// a row picked together with others.
const ROW_FOCUS_FILL: f32 = 0.08;
const ROW_MARK_FILL: f32 = 0.16;

/// How much of the theme's border color the edge of a selected pill keeps.
const PILL_EDGE: f32 = 0.8;

/// How much of white a pill is lifted by from the strip it stands on, on a
/// dark and on a light theme.
const LIFT_DARK: f32 = 0.07;
const LIFT_LIGHT: f32 = 0.7;

/// How much accent the selected pill of a focused group is tinted with, and
/// how strong its ring is.
const PILL_FOCUS_FILL: f32 = 0.05;
const PILL_FOCUS_RING: f32 = 0.5;

/// The same for a pill picked together with others.
const PILL_MARK_FILL: f32 = 0.16;
const PILL_MARK_RING: f32 = 0.4;

/// What a tab looks like, which depends on where it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabShape {
    /// A tab of an editor strip: as tall as the strip, with a separator
    /// after it, and the selected one opening onto the content below.
    Bar,
    /// A small rounded tab for a group of sessions in a toolbar.
    Chip,
    /// A flat tab with rounded top corners, as tall as the strip: the
    /// selected one takes the color of the editor below so the two read as
    /// one surface, and the focused group marks it with a short accent cap
    /// along its top; the rest are bare muted text.
    Compact,
    /// A fully rounded tab on a calm strip: the selected one is raised, and
    /// rings in the accent color when its group has the focus.
    Pill,
    /// A row of a list of tabs down the side of a group: as wide as the
    /// list, the selected one raised and marked with a short accent bar at
    /// its left, and a close button only under the pointer.
    Row,
}

/// How a pinned tab is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// As a tab with its name, a pin in place of its close button.
    Full,
    /// The icon alone, as wide as it needs to be.
    Compact,
}

/// How wide a pinned tab of `shape` is when drawn as [`Pin::Compact`], at a zoom of one: its icon
/// with the room a pill or a classic tab leaves around it.
#[must_use]
pub fn compact_width(shape: TabShape) -> f32 {
    match shape {
        TabShape::Pill | TabShape::Chip => COMPACT_PILL_WIDTH,
        TabShape::Bar | TabShape::Compact | TabShape::Row => COMPACT_BAR_WIDTH,
    }
}

/// The widths of a compact pinned tab.
const COMPACT_PILL_WIDTH: f32 = 30.0;
const COMPACT_BAR_WIDTH: f32 = 38.0;

/// Size of the pin that stands where the close button would be.
const PIN_GLYPH: f32 = 11.0;

/// Size and place of the dot that says a compact pinned tab has unsaved changes.
const PIN_DOT: f32 = 6.0;
const PIN_DOT_INSET: f32 = 4.0;

/// The surface a selected pill is raised to, standing on `track`.
fn raised(track: Hsla, dark: bool) -> Hsla {
    let lift = if dark { LIFT_DARK } else { LIFT_LIGHT };
    track.blend(hsla(0.0, 0.0, 1.0, lift))
}

/// The color of a selected pill on `theme`, which the capsules of tab groups
/// are tinted against.
pub fn pill_surface(theme: &Theme) -> Hsla {
    raised(theme.tab_bar, theme.is_dark())
}

/// The colors a tab is drawn from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Tones {
    pub foreground: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub accent: Hsla,
    pub tab: Hsla,
    pub tab_selected: Hsla,
    pub tab_selected_foreground: Hsla,
    /// What a selected pill is raised to.
    pub raised: Hsla,
    /// The border of a selected pill.
    pub edge: Hsla,
}

/// What a tab looks like at rest and under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Look {
    pub text: Hsla,
    pub hover_text: Hsla,
    pub background: Hsla,
    pub hover_background: Hsla,
    /// The dirty dot.
    pub dot: Hsla,
    /// The ring of a pill.
    pub border: Hsla,
    /// The accent cap along the top of a compact tab.
    pub cap: Hsla,
}

impl Look {
    /// The look of a tab of `shape`. `focused` says whether its group has
    /// the focus and `marked` whether it is picked with others, which only
    /// the shapes that show them care about.
    pub(crate) fn resolve(
        tones: Tones,
        shape: TabShape,
        selected: bool,
        focused: bool,
        marked: bool,
    ) -> Self {
        let clear = Hsla::transparent_black();
        let dot = if selected {
            tones.foreground
        } else {
            tones.muted
        };
        match (shape, selected) {
            (TabShape::Pill, _) => Self::pill(tones, selected, focused, marked),
            (TabShape::Row, _) => Self::row(tones, selected, focused, marked),
            (TabShape::Compact, _) => Self::compact(tones, selected, focused),
            (TabShape::Bar, true) => Self {
                text: tones.tab_selected_foreground,
                hover_text: tones.tab_selected_foreground,
                background: tones.tab_selected,
                hover_background: tones.tab_selected,
                dot,
                border: clear,
                cap: clear,
            },
            (TabShape::Bar, false) => Self {
                text: tones.tab,
                hover_text: tones.tab,
                background: clear,
                hover_background: tones.hover,
                dot,
                border: clear,
                cap: clear,
            },
            (TabShape::Chip, true) => Self {
                text: tones.foreground,
                hover_text: tones.foreground,
                background: tones.active,
                hover_background: tones.active,
                dot,
                border: clear,
                cap: clear,
            },
            (TabShape::Chip, false) => Self {
                text: tones.muted,
                hover_text: tones.foreground,
                background: clear,
                hover_background: tones.hover,
                dot,
                border: clear,
                cap: clear,
            },
        }
    }

    /// The look of a row of a tab list. The selected one is raised, and
    /// tinted with the accent while its group is `focused`; one `marked`
    /// with others is tinted more; the rest are bare until the pointer is
    /// on them.
    pub(crate) fn row(tones: Tones, selected: bool, focused: bool, marked: bool) -> Self {
        let clear = Hsla::transparent_black();
        let tint = |alpha: f32| tones.raised.blend(tones.accent.opacity(alpha));
        let (text, background) = if marked {
            (tones.foreground, tint(ROW_MARK_FILL))
        } else if selected && focused {
            (tones.foreground, tint(ROW_FOCUS_FILL))
        } else if selected {
            (tones.foreground, tones.raised)
        } else {
            (tones.muted, clear)
        };
        let lit = selected || marked;
        Self {
            text,
            hover_text: tones.foreground,
            background,
            hover_background: if lit { background } else { tones.hover },
            dot: if lit { tones.foreground } else { tones.muted },
            border: if selected {
                if focused { tones.accent } else { tones.muted }
            } else {
                clear
            },
            cap: clear,
        }
    }

    /// The look of a pill. The selected one is raised and rings in the
    /// accent color when its group is `focused`; one `marked` with others is
    /// tinted with the accent; the rest are bare until the pointer is on them.
    pub(crate) fn pill(tones: Tones, selected: bool, focused: bool, marked: bool) -> Self {
        let clear = Hsla::transparent_black();
        let tint = |alpha: f32| tones.raised.blend(tones.accent.opacity(alpha));
        let (text, background, border) = if selected && focused {
            (
                tones.foreground,
                tint(PILL_FOCUS_FILL),
                tones.accent.opacity(PILL_FOCUS_RING),
            )
        } else if selected {
            (tones.foreground, tones.raised, tones.edge)
        } else if marked {
            (
                tones.foreground,
                tint(PILL_MARK_FILL),
                tones.accent.opacity(PILL_MARK_RING),
            )
        } else {
            (tones.muted, clear, clear)
        };
        let lit = selected || marked;
        Self {
            text,
            hover_text: tones.foreground,
            background,
            hover_background: if lit { background } else { tones.hover },
            dot: if lit { tones.foreground } else { tones.muted },
            border,
            cap: clear,
        }
    }

    /// The look of a compact tab. The selected one takes the color of the
    /// editor and gains the accent cap while its group is `focused`; the
    /// rest are muted text that lights up under the pointer.
    pub(crate) fn compact(tones: Tones, selected: bool, focused: bool) -> Self {
        let clear = Hsla::transparent_black();
        Self {
            text: if selected {
                tones.tab_selected_foreground
            } else {
                tones.muted
            },
            hover_text: tones.tab_selected_foreground,
            background: if selected { tones.tab_selected } else { clear },
            hover_background: if selected {
                tones.tab_selected
            } else {
                tones.hover
            },
            dot: if selected {
                tones.foreground
            } else {
                tones.muted
            },
            border: clear,
            cap: if selected && focused {
                tones.accent.opacity(CAP_STRENGTH)
            } else {
                clear
            },
        }
    }
}

/// Whether the close button shows at rest: on the selected tab, unless a
/// dirty dot stands in its place. Under the pointer it always shows.
pub(crate) fn close_shows_at_rest(selected: bool, dirty: bool) -> bool {
    selected && !dirty
}

type CloseHandler = Rc<dyn Fn(&(), &mut Window, &mut App)>;

/// A tab with a label, and when closable a close button that shows on the
/// selected tab and under the pointer, with a dot in its place while the tab
/// has unsaved changes. A middle click closes it too.
///
/// ```ignore
/// TabItem::new(("tab", index))
///     .label(name)
///     .hint(parent_directory)
///     .selected(active)
///     .dirty(unsaved)
///     .on_click(cx.listener(move |this, _, window, cx| this.activate(index, window, cx)))
///     .on_close(cx.listener(move |this, _, window, cx| this.close(index, window, cx)))
/// ```
///
/// A context menu attaches as to any element. The handlers take the
/// callers' listeners as they come from `cx.listener`.
#[derive(IntoElement)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one independent way the caller draws the tab"
)]
pub struct TabItem {
    id: ElementId,
    base: Stateful<Div>,
    shape: TabShape,
    selected: bool,
    focused: bool,
    marked: bool,
    dirty: bool,
    underline: Option<Hsla>,
    label: SharedString,
    hint: Option<SharedString>,
    icon: Option<Icon>,
    file_icon: Option<FileIcon>,
    favicon: Option<Arc<Image>>,
    busy: bool,
    tip: Option<Tip>,
    width: Option<f32>,
    pin: Option<Pin>,
    on_close: Option<CloseHandler>,
}

delegate_element!(TabItem);

impl TabItem {
    /// A tab of the bar shape; `id` must be unique among the tabs of a
    /// window.
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: div().id(id.clone()),
            id,
            shape: TabShape::Bar,
            selected: false,
            focused: false,
            marked: false,
            dirty: false,
            underline: None,
            label: SharedString::default(),
            hint: None,
            icon: None,
            file_icon: None,
            favicon: None,
            busy: false,
            tip: None,
            width: None,
            pin: None,
            on_close: None,
        }
    }

    /// Which look the tab has.
    #[must_use]
    pub fn shape(mut self, shape: TabShape) -> Self {
        self.shape = shape;
        self
    }

    /// The text of the tab.
    #[must_use]
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = label.into();
        self
    }

    /// A muted note after the label, such as the folder that tells two
    /// files of one name apart.
    #[must_use]
    pub fn hint(mut self, hint: Option<SharedString>) -> Self {
        self.hint = hint;
        self
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The icon of a file before the label, in its hue; the tab that is not
    /// showing draws it fainter.
    #[must_use]
    pub fn file_icon(mut self, icon: FileIcon) -> Self {
        self.icon = Some(icon.glyph());
        self.file_icon = Some(icon);
        self
    }

    /// A picture before the label, such as the icon of a web page, in place of any icon.
    #[must_use]
    pub fn favicon(mut self, image: Option<Arc<Image>>) -> Self {
        self.favicon = image;
        self
    }

    /// Turns the icon into a spinner while something is loading.
    #[must_use]
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// What a tip says when the pointer rests on the tab, which a pill needs when its label is cut
    /// off to fit.
    #[must_use]
    pub fn tip(mut self, tip: impl Into<Tip>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// Gives the tab exactly `width` pixels, at a zoom of one, instead of the width of its label:
    /// a label that does not fit is cut off with an ellipsis, and the icon and the slot that
    /// holds the close button and the dot stay whole.
    #[must_use]
    pub fn width(mut self, width: Option<f32>) -> Self {
        self.width = width;
        self
    }

    /// Draws the tab as a pinned one: as [`Pin::Full`] it has a pin where the close button would
    /// be, as [`Pin::Compact`] it is its icon alone, whose width is [`compact_width`]. A middle
    /// click still closes it.
    #[must_use]
    pub fn pinned(mut self, pin: Option<Pin>) -> Self {
        self.pin = pin;
        self
    }

    /// Draws the tab as the one showing.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Tells a tab that its group of tabs has the focus, so the selected
    /// one shows it: a pill rings in the accent color, a compact tab wears
    /// an accent cap.
    #[must_use]
    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    /// Tints the tab as one of several picked together.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// Draws a thin line of `color` along the foot of the tab, as the mark
    /// of the group of tabs it belongs to.
    #[must_use]
    pub fn underline(mut self, color: Option<Hsla>) -> Self {
        self.underline = color;
        self
    }

    /// Shows a dot in place of the close button until the pointer is on the
    /// tab.
    #[must_use]
    pub fn dirty(mut self, dirty: bool) -> Self {
        self.dirty = dirty;
        self
    }

    /// Makes the tab closable: the close button and a middle click run
    /// `handler`.
    #[must_use]
    pub fn on_close(mut self, handler: impl Fn(&(), &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let tones = Tones {
            foreground: theme.foreground,
            muted: theme.muted_foreground,
            hover: theme.list_hover,
            active: theme.list_active,
            accent: theme.primary,
            tab: theme.tab_foreground,
            tab_selected: theme.tab_active,
            tab_selected_foreground: theme.tab_active_foreground,
            raised: pill_surface(theme),
            edge: theme.border.opacity(PILL_EDGE),
        };
        let (shape, selected) = (self.shape, self.selected);
        let look = Look::resolve(tones, shape, selected, self.focused, self.marked);
        let (hover, hover_text) = (look.hover_background, look.hover_text);
        let marked = self.marked && !selected && !matches!(shape, TabShape::Pill | TabShape::Row);
        let marked_background = theme.list_active;
        // A compact tab opens onto the editor, so its group's line stops
        // under it.
        let opens = shape == TabShape::Compact && selected;
        let underline = self.underline.filter(|_| !opens).map(group_line);
        let muted = theme.muted_foreground;
        let closable = self.on_close;
        let compact = self.pin == Some(Pin::Compact);
        // A pinned tab has a pin where the close button would be, and a compact one no slot.
        let slot = match self.pin {
            Some(Pin::Full) => Some(pin_slot(
                shape == TabShape::Pill,
                self.dirty.then_some(look.dot),
                muted,
            )),
            Some(Pin::Compact) => None,
            None => closable.clone().map(|handler| {
                close_slot(
                    &self.id,
                    shape == TabShape::Pill,
                    close_shows_at_rest(selected && shape != TabShape::Row, self.dirty),
                    self.dirty.then_some(look.dot),
                    handler,
                )
            }),
        };
        let sized = compact.then(|| compact_width(shape)).or(self.width);
        let hint = self
            .hint
            .filter(|_| !compact)
            .map(|hint| note(hint, muted, sized.is_some()));
        let label = div().min_w_0().whitespace_nowrap().child(self.label);
        let dot = (compact && self.dirty).then(|| corner_dot(look.dot));

        let base = self
            .base
            .group(GROUP)
            .flex()
            .flex_none()
            .items_center()
            .cursor_pointer()
            .relative()
            .text_color(look.text)
            .bg(look.background)
            .when(marked, |el| el.bg(marked_background))
            .hover(move |style| style.bg(hover).text_color(hover_text));
        let base = shaped(base, shape, (selected, slot.is_some()), &look, theme);
        let base = given_width(base, sized);
        // The icon of a compact tab is centered, so the room the shape keeps at its start goes.
        let base = if compact { base.px_0() } else { base };
        // A hue, when the file has one, otherwise what a pill's icon always had.
        let hue = self
            .file_icon
            .as_ref()
            .and_then(|icon| icon.color(cx))
            .map(|hue| quiet_unless(selected, hue));
        let icon_color =
            hue.or(matches!(shape, TabShape::Pill | TabShape::Row).then_some(look.dot));
        let mark = (shape == TabShape::Row && selected).then(|| row_mark(look.border));
        let cap = (shape == TabShape::Compact && look.cap.a > 0.0).then(|| cap(look.cap));
        let leading = leading(self.busy, self.favicon, self.icon, icon_color);
        let tab = base
            .when(compact, Styled::justify_center)
            .children(leading)
            .children((!compact).then(|| match shape {
                TabShape::Chip | TabShape::Pill | TabShape::Compact => {
                    label.overflow_hidden().text_ellipsis()
                }
                // The label takes what the row has, which keeps the close slot at its end.
                TabShape::Row => label.flex_1().overflow_hidden().text_ellipsis(),
                TabShape::Bar if sized.is_some() => label.overflow_hidden().text_ellipsis(),
                TabShape::Bar => label,
            }))
            .children(hint)
            .children(slot)
            .children(dot)
            .children(underline)
            .children(mark)
            .children(cap)
            .when_some(closable, |el, handler| {
                el.on_mouse_down(MouseButton::Middle, move |_, window, cx| {
                    handler(&(), window, cx);
                })
            });
        match self.tip {
            Some(tip) => tip::attach(tab, &self.id, tip, window, cx),
            None => tab,
        }
    }
}

/// The note after the label, such as the folder that tells two files of one name apart. In a tab
/// of a width of its own, `sized`, it gives way with the label.
fn note(hint: SharedString, color: Hsla, sized: bool) -> Div {
    let note = div()
        .whitespace_nowrap()
        .text_size(zoomed(HINT_SIZE))
        .text_color(color)
        .child(hint);
    if sized {
        note.min_w_0().overflow_hidden().text_ellipsis()
    } else {
        note.flex_none()
    }
}

/// `base` at exactly `width` pixels, at a zoom of one, when it has one of its own.
fn given_width(base: Stateful<Div>, width: Option<f32>) -> Stateful<Div> {
    match width {
        Some(width) => base
            .flex_none()
            .w(zoomed(width))
            .min_w(zoomed(width))
            .max_w(zoomed(width)),
        None => base,
    }
}

/// What stands before the label: a spinner while the tab loads, else the page's own icon, else
/// the glyph, in `color` when it has one.
fn leading(
    busy: bool,
    favicon: Option<Arc<Image>>,
    icon: Option<Icon>,
    color: Option<Hsla>,
) -> Option<AnyElement> {
    if busy {
        return Some(Spinner::new().size(ICON).into_any_element());
    }
    if let Some(image) = favicon {
        return Some(
            img(image)
                .size(zoomed(ICON))
                .flex_none()
                .rounded(px(2.0))
                .into_any_element(),
        );
    }
    icon.map(|icon| {
        let icon = icon.with_size(zoomed(ICON)).flex_none();
        match color {
            Some(color) => icon.text_color(color).into_any_element(),
            None => icon.into_any_element(),
        }
    })
}

/// The short bar of `color` at the left of the selected row of a list.
fn row_mark(color: Hsla) -> Div {
    div()
        .absolute()
        .left(zoomed(MARK_INSET))
        .top(zoomed((ROW_HEIGHT - MARK_LENGTH) / 2.0))
        .w(zoomed(MARK_WIDTH))
        .h(zoomed(MARK_LENGTH))
        .rounded_full()
        .bg(color)
}

/// The short accent line along the top of a selected compact tab, inset by
/// the corner radius so it runs only along the straight part of the edge.
fn cap(color: Hsla) -> Div {
    div()
        .absolute()
        .top_0()
        .left(zoomed(COMPACT_RADIUS))
        .right(zoomed(COMPACT_RADIUS))
        .h(zoomed(CAP_THICKNESS))
        .rounded_b_full()
        .bg(color)
}

/// The room around the label of a tab of a shape, at a zoom of one: what it takes besides its
/// label, its icon, its note and its slot.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Room {
    left: f32,
    right: f32,
    /// Between the parts of the tab.
    gap: f32,
    /// The lines of its edges that take width.
    lines: f32,
    /// The side of the slot that holds the close button and the dot.
    slot: f32,
}

impl Room {
    /// The room of a tab of `shape`; `closable` says whether a close slot ends it, which a pill
    /// and a chip leave less after when it does.
    fn of(shape: TabShape, closable: bool) -> Self {
        let end =
            |closable_end: f32, plain_end: f32| if closable { closable_end } else { plain_end };
        match shape {
            // A tab without a close button has the room of one at its end, so its label does not
            // sit against the edge.
            TabShape::Pill => Self {
                left: 7.0,
                right: end(2.0, 7.0),
                gap: 4.0,
                lines: 2.0,
                slot: PILL_SLOT,
            },
            TabShape::Chip => Self {
                left: 8.0,
                right: end(2.0, 8.0),
                gap: 4.0,
                lines: 0.0,
                slot: SLOT,
            },
            TabShape::Bar => Self {
                left: 10.0,
                right: 4.0,
                gap: 6.0,
                lines: 1.0,
                slot: SLOT,
            },
            TabShape::Compact => Self {
                left: 10.0,
                right: 4.0,
                gap: 6.0,
                lines: 0.0,
                slot: SLOT,
            },
            TabShape::Row => Self {
                left: 14.0,
                right: 4.0,
                gap: 6.0,
                lines: 0.0,
                slot: SLOT,
            },
        }
    }
}

/// The size of the text of the label of a tab of `shape`, at a zoom of one, for measuring it.
pub fn label_size(shape: TabShape) -> f32 {
    match shape {
        TabShape::Pill | TabShape::Chip => PILL_TEXT,
        TabShape::Bar | TabShape::Compact | TabShape::Row => TEXT,
    }
}

/// The size of the text of the note after the label, at a zoom of one.
pub const HINT_SIZE: f32 = 11.5;

/// How wide a tab of `shape` is with its whole label: the room around it, its icon when it has
/// one, the `label` and the `hint` after it when there is one (their widths, in pixels at a zoom
/// of one, as the text of [`label_size`] and [`HINT_SIZE`] is) and the slot of its close button.
/// A pill or a compact tab is no wider than its label may make it and no narrower than a pill
/// can be drawn.
pub fn natural_width(
    shape: TabShape,
    label: f32,
    hint: Option<f32>,
    icon: bool,
    closable: bool,
) -> f32 {
    let room = Room::of(shape, closable);
    let parts = [
        icon.then_some(ICON),
        Some(label),
        hint,
        closable.then_some(room.slot),
    ];
    let (inside, count) = parts
        .iter()
        .flatten()
        .fold((0.0, 0_u8), |(sum, count), part| (sum + part, count + 1));
    let width = room.left
        + room.right
        + room.lines
        + inside
        + room.gap * f32::from(count.saturating_sub(1));
    match shape {
        TabShape::Pill => width.clamp(PILL_MIN_WIDTH, PILL_MAX_WIDTH),
        TabShape::Compact => width.min(PILL_MAX_WIDTH),
        TabShape::Bar | TabShape::Chip | TabShape::Row => width,
    }
}

/// The line along the foot of a tab, in the color of its tab group.
fn group_line(color: Hsla) -> Div {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(zoomed(UNDERLINE))
        .bg(color)
}

/// The dot of unsaved changes on the corner of a compact pinned tab.
fn corner_dot(color: Hsla) -> Div {
    div()
        .absolute()
        .top(zoomed(PIN_DOT_INSET))
        .right(zoomed(PIN_DOT_INSET))
        .size(zoomed(PIN_DOT))
        .rounded_full()
        .bg(color)
}

/// `hue`, softened while the tab is not the selected one.
fn quiet_unless(selected: bool, hue: Hsla) -> Hsla {
    if selected {
        hue
    } else {
        hue.opacity(QUIET_ICON)
    }
}

/// The slot at the end of a pinned tab: a pin, or the dot of unsaved changes in `dot` color in
/// its place. A `pill` has a smaller one.
fn pin_slot(pill: bool, dot: Option<Hsla>, color: Hsla) -> Div {
    let slot = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(zoomed(if pill { PILL_SLOT } else { SLOT }));
    match dot {
        Some(dot) => slot.child(
            div()
                .size(zoomed(if pill { PILL_DOT } else { DOT }))
                .rounded_full()
                .bg(dot),
        ),
        None => slot.child(
            Icon::new(IconName::Pin)
                .with_size(zoomed(PIN_GLYPH))
                .text_color(color),
        ),
    }
}

/// The size, spacing and borders a tab of `shape` has; `closable` says whether a close slot ends it.
fn shaped(
    base: Stateful<Div>,
    shape: TabShape,
    (selected, closable): (bool, bool),
    look: &Look,
    theme: &Theme,
) -> Stateful<Div> {
    let border = look.border;
    let room = Room::of(shape, closable);
    let (left, right, gap) = (zoomed(room.left), zoomed(room.right), zoomed(room.gap));
    match shape {
        TabShape::Bar => base
            .h_full()
            .pl(left)
            .pr(right)
            .gap(gap)
            .text_size(zoomed(TEXT))
            .border_r_1()
            .border_color(theme.border)
            // The selected tab has no bottom border so it opens onto the
            // content; the padding stands in for it to keep labels level.
            .when(selected, |el| el.pb(hairline()))
            .when(!selected, |el| el.border_b(hairline())),
        TabShape::Compact => base
            .h_full()
            .max_w(zoomed(PILL_MAX_WIDTH))
            .pl(left)
            .pr(right)
            .gap(gap)
            .rounded_t(zoomed(COMPACT_RADIUS))
            .text_size(zoomed(TEXT))
            // As the classic tab, the selected one has no bottom border so
            // it opens onto the content; the padding stands in for it.
            .border_color(theme.border)
            .when(selected, |el| el.pb(hairline()))
            .when(!selected, |el| el.border_b(hairline())),
        TabShape::Chip => base
            .h(crisp(FieldSize::Small.height()))
            .max_w(zoomed(CHIP_MAX_WIDTH))
            .pl(left)
            .pr(right)
            .gap(gap)
            .rounded(theme.radius)
            .text_size(zoomed(PILL_TEXT)),
        // A pill gives up width before it is cut off, and shows what is left with an ellipsis.
        TabShape::Pill => base
            .flex_shrink(1.0)
            // Without a width of its own to give up to, a pill is as wide as its whole label.
            .min_w(zoomed(PILL_MIN_WIDTH))
            .h(crisp(PILL_HEIGHT))
            .max_w(zoomed(PILL_MAX_WIDTH))
            .pl(left)
            .pr(right)
            .gap(gap)
            .rounded(zoomed(PILL_RADIUS))
            .border_1()
            .border_color(border)
            .text_size(zoomed(PILL_TEXT)),
        TabShape::Row => base
            .w_full()
            .h(crisp(ROW_HEIGHT))
            .pl(left)
            .pr(right)
            .gap(gap)
            .rounded(zoomed(PILL_RADIUS))
            .text_size(zoomed(TEXT)),
    }
}

/// The slot at the end of a closable tab: the close button, which shows
/// at rest when `at_rest` and under the pointer, and the dirty dot in
/// `dot` color, which gives way to the button under the pointer. A `pill`
/// has a smaller one.
fn close_slot(
    id: &ElementId,
    pill: bool,
    at_rest: bool,
    dot: Option<Hsla>,
    close: CloseHandler,
) -> Div {
    let button = IconButton::new((id.clone(), "close"), IconName::X);
    let button = if pill { button.pill() } else { button.tab() }
        .tooltip("Close")
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            close(&(), window, cx);
        });
    div()
        .relative()
        .flex_none()
        .size(zoomed(if pill { PILL_SLOT } else { SLOT }))
        .child(
            div()
                .absolute()
                .inset_0()
                .when(!at_rest, Styled::invisible)
                .group_hover(GROUP, Styled::visible)
                .child(button),
        )
        .when_some(dot, |el, color| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group_hover(GROUP, Styled::invisible)
                    .child(
                        div()
                            .size(zoomed(if pill { PILL_DOT } else { DOT }))
                            .rounded_full()
                            .bg(color),
                    ),
            )
        })
}

#[cfg(test)]
mod tests {
    use gpui_kit::hsla;

    use super::*;

    fn tones() -> Tones {
        Tones {
            foreground: hsla(0.0, 0.0, 0.95, 1.0),
            muted: hsla(0.0, 0.0, 0.6, 1.0),
            hover: hsla(0.0, 0.0, 0.2, 1.0),
            active: hsla(0.0, 0.0, 0.3, 1.0),
            accent: hsla(0.6, 0.8, 0.5, 1.0),
            tab: hsla(0.0, 0.0, 0.7, 1.0),
            tab_selected: hsla(0.0, 0.0, 0.1, 1.0),
            tab_selected_foreground: hsla(0.0, 0.0, 1.0, 1.0),
            raised: hsla(0.0, 0.0, 0.16, 1.0),
            edge: hsla(0.0, 0.0, 0.3, 0.8),
        }
    }

    #[test]
    fn a_selected_bar_tab_takes_the_editor_colors() {
        let look = Look::resolve(tones(), TabShape::Bar, true, false, false);
        assert_eq!(look.background, tones().tab_selected);
        assert_eq!(look.text, tones().tab_selected_foreground);
        assert_eq!(look.hover_background, look.background);
    }

    #[test]
    fn an_idle_bar_tab_tints_under_the_pointer() {
        let look = Look::resolve(tones(), TabShape::Bar, false, false, false);
        assert_eq!(look.background, Hsla::transparent_black());
        assert_eq!(look.hover_background, tones().hover);
        assert_eq!(look.text, tones().tab);
    }

    #[test]
    fn chips_are_tinted_when_selected_and_lit_when_pointed_at() {
        let selected = Look::resolve(tones(), TabShape::Chip, true, false, false);
        assert_eq!(selected.background, tones().active);
        let idle = Look::resolve(tones(), TabShape::Chip, false, false, false);
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_text, tones().foreground);
        assert_eq!(idle.hover_background, tones().hover);
    }

    #[test]
    fn a_selected_pill_is_raised_and_rings_in_the_accent_only_when_focused() {
        let neutral = Look::pill(tones(), true, false, false);
        assert_eq!(neutral.background, tones().raised);
        assert_eq!(neutral.border, tones().edge);
        assert_eq!(neutral.text, tones().foreground);
        let focused = Look::pill(tones(), true, true, false);
        assert_ne!(focused.background, neutral.background);
        assert!((focused.border.h - tones().accent.h).abs() < f32::EPSILON);
        assert_eq!(focused.hover_background, focused.background);
        assert_eq!(
            Look::resolve(tones(), TabShape::Pill, true, false, false),
            neutral
        );
    }

    #[test]
    fn a_bare_pill_lights_up_under_the_pointer() {
        let idle = Look::pill(tones(), false, true, false);
        assert_eq!(idle.background, Hsla::transparent_black());
        assert_eq!(idle.border, Hsla::transparent_black());
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_text, tones().foreground);
        assert_eq!(idle.hover_background, tones().hover);
    }

    #[test]
    fn a_pill_picked_with_others_is_tinted_with_the_accent() {
        let marked = Look::pill(tones(), false, false, true);
        assert_ne!(marked.background, Hsla::transparent_black());
        assert!((marked.border.h - tones().accent.h).abs() < f32::EPSILON);
        assert_eq!(marked.text, tones().foreground);
        assert_eq!(marked.hover_background, marked.background);
    }

    #[test]
    fn a_selected_compact_tab_takes_the_editor_colors_and_caps_only_when_focused() {
        let neutral = Look::compact(tones(), true, false);
        assert_eq!(neutral.background, tones().tab_selected);
        assert_eq!(neutral.text, tones().tab_selected_foreground);
        assert_eq!(neutral.cap, Hsla::transparent_black());
        assert_eq!(neutral.hover_background, neutral.background);
        let focused = Look::compact(tones(), true, true);
        assert!((focused.cap.h - tones().accent.h).abs() < f32::EPSILON);
        assert!(focused.cap.a > 0.0);
        assert_eq!(
            Look::resolve(tones(), TabShape::Compact, true, true, false),
            focused
        );
    }

    #[test]
    fn a_bare_compact_tab_is_muted_and_lifts_under_the_pointer() {
        let idle = Look::compact(tones(), false, true);
        assert_eq!(idle.background, Hsla::transparent_black());
        assert_eq!(idle.cap, Hsla::transparent_black());
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_text, tones().tab_selected_foreground);
        assert_eq!(idle.hover_background, tones().hover);
    }

    #[test]
    fn a_selected_row_is_raised_and_marked_in_the_accent_only_when_focused() {
        let neutral = Look::row(tones(), true, false, false);
        assert_eq!(neutral.background, tones().raised);
        assert_eq!(neutral.text, tones().foreground);
        assert_eq!(neutral.border, tones().muted);
        let focused = Look::row(tones(), true, true, false);
        assert_ne!(focused.background, neutral.background);
        assert_eq!(focused.border, tones().accent);
        assert_eq!(focused.hover_background, focused.background);
        assert_eq!(
            Look::resolve(tones(), TabShape::Row, true, false, false),
            neutral
        );
    }

    #[test]
    fn a_bare_row_lights_up_under_the_pointer_and_has_no_mark() {
        let idle = Look::row(tones(), false, true, false);
        assert_eq!(idle.background, Hsla::transparent_black());
        assert_eq!(idle.border, Hsla::transparent_black());
        assert_eq!(idle.text, tones().muted);
        assert_eq!(idle.hover_background, tones().hover);
        assert_eq!(idle.hover_text, tones().foreground);
    }

    #[test]
    fn a_row_picked_with_others_is_tinted_more_than_a_focused_one() {
        let marked = Look::row(tones(), false, false, true);
        assert_ne!(marked.background, Hsla::transparent_black());
        assert_ne!(
            marked.background,
            Look::row(tones(), true, true, false).background
        );
        assert_eq!(marked.text, tones().foreground);
        assert_eq!(marked.hover_background, marked.background);
    }
    #[test]
    fn pills_stand_lighter_than_their_strip_on_dark_and_light_themes() {
        let dark = hsla(0.62, 0.15, 0.1, 1.0);
        let light = hsla(0.6, 0.1, 0.94, 1.0);
        assert!(raised(dark, true).l > dark.l);
        assert!(raised(dark, true).l < 0.3);
        assert!(raised(light, false).l > light.l);
        // On light themes the pill ends up nearly white.
        assert!(raised(light, false).l > 0.97);
        assert!((raised(dark, true).a - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_dot_is_dim_on_tabs_that_are_not_showing() {
        assert_eq!(
            Look::resolve(tones(), TabShape::Bar, true, false, false).dot,
            tones().foreground
        );
        assert_eq!(
            Look::resolve(tones(), TabShape::Bar, false, false, false).dot,
            tones().muted
        );
    }

    #[test]
    fn a_tab_is_as_wide_as_the_room_around_its_parts_and_its_parts() {
        // A pill: the line on each side and the padding, the icon, the label and the slot, with
        // a gap between each two of them.
        let pill = natural_width(TabShape::Pill, 60.0, None, true, true);
        assert!((pill - (2.0 + 7.0 + 2.0 + 13.0 + 60.0 + 14.0 + 2.0 * 4.0)).abs() < 0.001);
        // A note after the label adds its width and a gap.
        let noted = natural_width(TabShape::Pill, 60.0, Some(24.0), true, true);
        assert!((noted - pill - 24.0 - 4.0).abs() < 0.001);
        // Without a close slot the pill keeps the room of one at its end.
        let plain = natural_width(TabShape::Pill, 60.0, None, true, false);
        assert!((plain - (2.0 + 7.0 + 7.0 + 13.0 + 60.0 + 4.0)).abs() < 0.001);
        let bar = natural_width(TabShape::Bar, 60.0, None, true, true);
        assert!((bar - (10.0 + 4.0 + 1.0 + 13.0 + 60.0 + 16.0 + 2.0 * 6.0)).abs() < 0.001);
    }

    #[test]
    fn a_pill_is_never_narrower_or_wider_than_it_can_be_drawn() {
        assert!(
            (natural_width(TabShape::Pill, 0.0, None, false, false) - PILL_MIN_WIDTH).abs() < 0.001
        );
        assert!(
            (natural_width(TabShape::Pill, 900.0, None, true, true) - PILL_MAX_WIDTH).abs() < 0.001
        );
        assert!(
            (natural_width(TabShape::Compact, 900.0, None, true, true) - PILL_MAX_WIDTH).abs()
                < 0.001
        );
        // A classic tab has no limit but its label.
        assert!(natural_width(TabShape::Bar, 900.0, None, true, true) > 900.0);
    }

    #[test]
    fn the_label_of_a_pill_is_set_smaller_than_the_others() {
        assert!(label_size(TabShape::Pill) < label_size(TabShape::Bar));
        assert!((label_size(TabShape::Bar) - label_size(TabShape::Compact)).abs() < f32::EPSILON);
    }

    #[test]
    fn a_dirty_tab_shows_its_dot_instead_of_the_button() {
        assert!(close_shows_at_rest(true, false));
        assert!(!close_shows_at_rest(true, true));
        assert!(!close_shows_at_rest(false, false));
        assert!(!close_shows_at_rest(false, true));
    }
}
